//! `cargo run -p gs_boost --example boost_cli -- --boost-test <report>` or `-- --undo-system-changes`:
//! the two command-line modes on their own.
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let code = if let Some(i) = args.iter().position(|a| a == "--boost-test") {
        gs_boost::boost_test_cli(args.get(i + 1).map(String::as_str).unwrap_or("boost-test.txt"))
    } else if args.iter().any(|a| a == "--undo-system-changes") {
        gs_boost::undo_cli()
    } else {
        eprintln!("usage: boost_cli --boost-test <report> | --undo-system-changes");
        2
    };
    std::process::exit(code);
}
