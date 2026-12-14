//! Cover, background, logo and header art (Artwork in version 2): first from Steam's local cache, then
//! (optionally) from the Steam store's image servers. Files go to %LOCALAPPDATA%\GameShelf\art and are named
//! `<Safe(Id)>_<ticks>_cover.jpg` and so on, exactly as version 2 named them.

use crate::net::{self, combine, get_extension, get_file_name, lower_invariant};
use gs_core::exes::norm;
use gs_core::util::{exists, safe};
use gs_core::{empty, store, GameEntry};
use regex::Regex;
use serde_json::Value;
use std::io::{self, Read};
use std::sync::OnceLock;
use std::time::Duration;

const HOSTS: [&str; 3] = [
    "https://shared.steamstatic.com/store_item_assets/steam/apps/{0}/{1}",
    "https://cdn.cloudflare.steamstatic.com/steam/apps/{0}/{1}",
    "https://cdn.akamai.steamstatic.com/steam/apps/{0}/{1}",
];

/// The web client version 2 used (Artwork.Client): User-Agent "GameShelf/1.0", 10 s to connect and 10 s
/// per read/write, gzip, redirects followed, HTTP errors (4xx/5xx) are errors. TLS 1.2/1.3 (rustls).
/// Cheap to clone; usable from any thread.
#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
}

impl Client {
    /// WebClient.DownloadData: the whole body.
    pub fn download_data(&self, url: &str) -> Result<Vec<u8>, String> {
        let resp = self.agent.get(url).call().map_err(|e| e.to_string())?;
        let mut buf = Vec::new();
        resp.into_reader().read_to_end(&mut buf).map_err(|e| e.to_string())?;
        Ok(buf)
    }

    /// WebClient.DownloadString with UTF-8 (byte-order mark dropped).
    pub fn download_string(&self, url: &str) -> Result<String, String> {
        Ok(net::utf8_text(&self.download_data(url)?))
    }
}

/// Artwork.NewClient()
pub fn new_client() -> Client {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(10))
        .timeout_write(Duration::from_secs(10))
        .user_agent("GameShelf/1.0")
        .redirects(50)
        .build();
    Client { agent }
}

/// True when the cover, background or logo is missing.
pub fn needs_art(g: &GameEntry) -> bool {
    !exists(&g.cover_path) || !exists(&g.hero_path) || !exists(&g.logo_path)
}

/// Forgets the art (custom cover/background are kept) so it is looked for again.
pub fn reset(g: &mut GameEntry) {
    if !g.custom_cover {
        g.cover_path = None;
    }
    if !g.custom_hero {
        g.hero_path = None;
    }
    g.logo_path = None;
    g.header_path = None;
    g.artwork_tried = false;
}

fn art_dir() -> String {
    store::art_dir().to_string_lossy().into_owned()
}

/// Copies a picture the user chose into the art folder as `<Safe(Id)>_<kind>_<ticks><ext>` and returns the
/// new path. `kind` is "cover" or "hero". The caller sets CoverPath/HeroPath and CustomCover/CustomHero.
pub fn copy_custom(src: &str, g: &GameEntry, kind: &str) -> io::Result<String> {
    let dir = art_dir();
    std::fs::create_dir_all(&dir)?;
    let dest = combine(&dir, &format!("{}_{}_{}{}", safe(g.id.as_deref()), kind, net::ticks_now(), get_extension(src)));
    std::fs::copy(src, &dest)?;
    Ok(dest)
}

/// Copies art from Steam's library cache (steam\appcache\librarycache) for games with a SteamAppId; only fills
/// what is missing and never replaces custom art. `steam_path` is `scanner::steam_path()`.
/// Err only when the art folder can't be created (version 2 threw there).
pub fn from_steam_cache(g: &mut GameEntry, steam_path: Option<&str>) -> io::Result<()> {
    let Some(steam) = steam_path else { return Ok(()) };
    if empty(&g.steam_app_id) {
        return Ok(());
    }
    let app = gs_core::s(&g.steam_app_id).to_string();
    let cache = combine(steam, "appcache\\librarycache");
    if !net::dir_exists(&cache) {
        return Ok(());
    }
    let mut files: Vec<String> = Vec::new();
    let _ = (|| -> io::Result<()> {
        let sub = combine(&cache, &app);
        if net::dir_exists(&sub) {
            files.extend(net::all_files(&sub)?);
        }
        files.extend(net::find(&cache, &format!("{app}_*"), false)?);
        Ok(())
    })();
    files.retain(|f| std::fs::metadata(f).map(|m| m.len() > 2048).unwrap_or(false));
    if files.is_empty() {
        return Ok(());
    }
    let dir = art_dir();
    std::fs::create_dir_all(&dir)?;
    let b = format!("{}_{}", safe(g.id.as_deref()), net::ticks_now());
    if !g.custom_cover && !exists(&g.cover_path) {
        g.cover_path = copy_pick(
            &dir,
            &files,
            &app,
            &["library_600x900_2x.jpg", "library_600x900.jpg", "library_capsule_2x.jpg", "library_capsule.jpg"],
            &format!("{b}_cover"),
        );
    }
    if !g.custom_hero && !exists(&g.hero_path) {
        g.hero_path = copy_pick(&dir, &files, &app, &["library_hero_2x.jpg", "library_hero.jpg"], &format!("{b}_hero"));
    }
    if !exists(&g.logo_path) {
        g.logo_path = copy_pick(&dir, &files, &app, &["logo_2x.png", "logo.png"], &format!("{b}_logo"));
    }
    if !exists(&g.header_path) {
        g.header_path = copy_pick(&dir, &files, &app, &["header.jpg", "library_header.jpg"], &format!("{b}_header"));
    }
    Ok(())
}

/// The first of `names` found (as "<name>" or "<appid>_<name>") copied into the art folder; when the copy
/// fails, the cache file itself.
fn copy_pick(dir: &str, files: &[String], app_id: &str, names: &[&str], dest_base: &str) -> Option<String> {
    for n in names {
        let with_id = format!("{app_id}_{n}");
        let Some(f) = files.iter().find(|x| {
            let fname = lower_invariant(get_file_name(x));
            fname == *n || fname == with_id
        }) else {
            continue;
        };
        let dest = combine(dir, &format!("{dest_base}{}", get_extension(f)));
        return match std::fs::copy(f, &dest) {
            Ok(_) => Some(dest),
            Err(_) => Some(f.clone()),
        };
    }
    None
}

/// Downloads missing art from the Steam store. The app id is SteamAppId, else StoreAppId, else a store
/// search by name (which then becomes StoreAppId). Network errors are ignored. Blocking (up to a few
/// requests of 10 s each): call it from a worker thread. Err only when the art folder can't be created.
pub fn fetch_online(g: &mut GameEntry) -> io::Result<()> {
    let wc = new_client();
    let mut app_id = g.steam_app_id.clone().filter(|x| !x.is_empty());
    if app_id.is_none() {
        app_id = g.store_app_id.clone().filter(|x| !x.is_empty());
    }
    if app_id.is_none() {
        app_id = search(&wc, g.name.as_deref()).filter(|x| !x.is_empty());
    }
    let Some(app_id) = app_id else { return Ok(()) };
    if empty(&g.steam_app_id) {
        g.store_app_id = Some(app_id.clone());
    }
    let dir = art_dir();
    std::fs::create_dir_all(&dir)?;
    let b = format!("{}_{}", safe(g.id.as_deref()), net::ticks_now());
    if !g.custom_cover && !exists(&g.cover_path) {
        g.cover_path =
            download(&wc, &dir, &app_id, &["library_600x900_2x.jpg", "library_600x900.jpg"], &format!("{b}_cover.jpg"));
    }
    if !g.custom_hero && !exists(&g.hero_path) {
        g.hero_path = download(&wc, &dir, &app_id, &["library_hero.jpg"], &format!("{b}_hero.jpg"));
    }
    if !exists(&g.logo_path) {
        g.logo_path = download(&wc, &dir, &app_id, &["logo.png"], &format!("{b}_logo.png"));
    }
    if !exists(&g.header_path) {
        g.header_path = download(&wc, &dir, &app_id, &["header.jpg"], &format!("{b}_header.jpg"));
    }
    Ok(())
}

/// Tries every name on every host; the first answer over 2 KB is saved.
fn download(wc: &Client, dir: &str, app_id: &str, names: &[&str], file_name: &str) -> Option<String> {
    let dest = combine(dir, file_name);
    for n in names {
        for h in HOSTS {
            let url = h.replace("{0}", app_id).replace("{1}", n);
            if let Ok(data) = wc.download_data(&url) {
                if data.len() > 2048 && std::fs::write(&dest, &data).is_ok() {
                    return Some(dest);
                }
            }
        }
    }
    None
}

/// Finds a game's Steam app id by name with the store search: an exact match (letters and digits only,
/// case ignored) wins, else the first result that starts with the name or that the name starts with.
/// None when nothing matches or the search fails.
pub fn search(wc: &Client, name: Option<&str>) -> Option<String> {
    let json = wc.download_string(&search_url(name)?).ok()?;
    pick_search_result(&json, name)
}

/// The query version 2 sent ("’" -> "'", ":™®©" -> " ", trimmed), None when shorter than 2.
fn search_query(name: Option<&str>) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new("[:\u{2122}\u{00AE}\u{00A9}]").unwrap());
    let q = name.unwrap_or("").replace('\u{2019}', "'");
    let q = re.replace_all(&q, " ").trim().to_string();
    if q.encode_utf16().count() < 2 {
        None
    } else {
        Some(q)
    }
}

fn search_url(name: Option<&str>) -> Option<String> {
    let q = search_query(name)?;
    Some(format!(
        "https://store.steampowered.com/api/storesearch/?term={}&l=english&cc=US",
        net::escape_data_string(&q)
    ))
}

fn pick_search_result(json: &str, name: Option<&str>) -> Option<String> {
    let q = search_query(name)?;
    let o: Value = serde_json::from_str(json).ok()?;
    let items = o.as_object()?.get("items")?.as_array()?;
    let target = norm(&q);
    let mut partial: Option<String> = None;
    for it in items {
        let Some(d) = it.as_object() else { continue };
        let (Some(id), Some(nm)) = (d.get("id"), d.get("name")) else { continue };
        let n = norm(&net::conv(nm));
        let id = net::conv(id);
        if n == target {
            return Some(id);
        }
        if partial.is_none() && n.len() > 2 && target.len() > 2 && (n.starts_with(&target) || target.starts_with(&n)) {
            partial = Some(id);
        }
    }
    partial
}

#[cfg(test)]
mod t {
    use super::*;

    #[test]
    fn search_parsing() {
        assert_eq!(
            search_url(Some("Marvel’s Spider-Man: Miles Morales™")).unwrap(),
            "https://store.steampowered.com/api/storesearch/?term=Marvel%27s%20Spider-Man%20%20Miles%20Morales&l=english&cc=US"
        );
        assert!(search_url(Some(" : ")).is_none());
        assert!(search_url(None).is_none());
        let json = r#"{"total":3,"items":[
            {"type":"app","name":"Hades II Soundtrack","id":111},
            {"type":"app","name":"HADES II","id":1145350},
            {"type":"app","name":"Hades","id":1145360}]}"#;
        assert_eq!(pick_search_result(json, Some("Hades II")).as_deref(), Some("1145350"));
        // no exact match: the first partial one
        assert_eq!(pick_search_result(json, Some("Hades II Sound")).as_deref(), Some("111"));
        assert_eq!(pick_search_result(json, Some("Portal")), None);
        assert_eq!(pick_search_result("[]", Some("Hades")), None);
        assert_eq!(pick_search_result(r#"{"items":"x"}"#, Some("Hades")), None);
    }

    #[test]
    fn reset_keeps_custom() {
        let mut g = GameEntry {
            cover_path: Some("c".into()),
            hero_path: Some("h".into()),
            logo_path: Some("l".into()),
            header_path: Some("x".into()),
            custom_cover: true,
            artwork_tried: true,
            ..Default::default()
        };
        reset(&mut g);
        assert_eq!(g.cover_path.as_deref(), Some("c"));
        assert!(g.hero_path.is_none() && g.logo_path.is_none() && g.header_path.is_none());
        assert!(!g.artwork_tried);
        assert!(needs_art(&g));
    }

    #[test]
    fn steam_cache_pick() {
        let root = std::env::temp_dir().join(format!("gs_scan_art_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache = root.join("appcache").join("librarycache");
        let sub = cache.join("620");
        std::fs::create_dir_all(sub.join("abc")).unwrap();
        std::fs::write(sub.join("library_600x900.jpg"), vec![1u8; 4000]).unwrap();
        std::fs::write(sub.join("abc").join("library_600x900_2x.jpg"), vec![2u8; 4000]).unwrap();
        std::fs::write(sub.join("logo.png"), vec![3u8; 100]).unwrap(); // too small
        std::fs::write(cache.join("620_library_hero.jpg"), vec![4u8; 4000]).unwrap();
        std::fs::write(cache.join("620_LOGO.PNG"), vec![5u8; 4000]).unwrap();
        let files = {
            let mut f = net::all_files(&sub.to_string_lossy()).unwrap();
            f.extend(net::find(&cache.to_string_lossy(), "620_*", false).unwrap());
            f.retain(|x| std::fs::metadata(x).map(|m| m.len() > 2048).unwrap_or(false));
            f
        };
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let out = out.to_string_lossy().into_owned();
        let cover = copy_pick(&out, &files, "620", &["library_600x900_2x.jpg", "library_600x900.jpg"], "steam_620_9_cover")
            .unwrap();
        assert_eq!(cover, format!("{out}\\steam_620_9_cover.jpg"));
        assert_eq!(std::fs::read(&cover).unwrap()[0], 2); // the 2x one in the subfolder
        let hero = copy_pick(&out, &files, "620", &["library_hero_2x.jpg", "library_hero.jpg"], "b_hero").unwrap();
        assert_eq!(std::fs::read(hero).unwrap()[0], 4);
        let logo = copy_pick(&out, &files, "620", &["logo_2x.png", "logo.png"], "b_logo").unwrap();
        assert_eq!(logo, format!("{out}\\b_logo.PNG"));
        assert!(copy_pick(&out, &files, "620", &["header.jpg"], "b_header").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
