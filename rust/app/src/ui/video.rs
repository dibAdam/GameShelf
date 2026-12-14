//! The trailer's picture on the graphics card: one GL texture that each decoded picture is copied straight
//! into (not through an egui image and its texture manager first). egui draws it under one fixed id, so a new
//! picture needs no egui pass: the window loop repaints the last pass's triangles with it.

use std::sync::Arc;

use glow::HasContext;

use crate::shell::Gfx;
use crate::sys::trailers::{Frame, Player};

pub struct VideoTex {
    gl: Arc<glow::Context>,
    tex: glow::Texture,
    size: [u32; 2],
    pub id: egui::TextureId,
}

impl VideoTex {
    pub fn new(gfx: &mut Gfx<'_>) -> Option<VideoTex> {
        let gl = gfx.gl.clone();
        // SAFETY: the window's GL context is current while the UI runs; the texture is only used by it.
        let tex = unsafe { gl.create_texture() }.ok()?;
        // SAFETY: as above; the texture was just made.
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            // the same settings egui uses for TextureOptions::LINEAR
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
        }
        let id = gfx.painter.register_native_texture(tex);
        let mut v = VideoTex { gl, tex, size: [0, 0], id };
        v.release();
        Some(v)
    }

    /// Puts a picture on screen and gives its memory back to the player.
    pub fn show(&mut self, f: Frame, pl: &Player) {
        self.upload(f.width, f.height, &f.rgba);
        pl.recycle(f);
    }

    /// Copies one picture (straight RGBA, `w * h * 4` bytes) into the texture.
    fn upload(&mut self, w: u32, h: u32, rgba: &[u8]) {
        if w == 0 || h == 0 || rgba.len() < (w * h * 4) as usize {
            return;
        }
        let data = glow::PixelUnpackData::Slice(Some(&rgba[..(w * h * 4) as usize]));
        // SAFETY: the GL context is current during the UI pass; `data` holds exactly w*h RGBA texels.
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.tex));
            self.gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            if self.size == [w, h] {
                self.gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, w as i32, h as i32, glow::RGBA, glow::UNSIGNED_BYTE, data);
            } else {
                // egui's own textures are plain RGBA8 too (not sRGB), so colours come out the same
                self.gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w as i32, h as i32, 0, glow::RGBA, glow::UNSIGNED_BYTE, data);
                self.size = [w, h];
            }
        }
    }

    /// Frees the picture's memory (keeps a single black pixel).
    pub fn release(&mut self) {
        if self.size != [1, 1] {
            self.upload(1, 1, &[0, 0, 0, 255]);
        }
    }
}
