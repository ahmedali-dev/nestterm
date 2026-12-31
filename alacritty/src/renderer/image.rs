//! A picture drawn behind the terminal.

use std::ffi::CStr;
use std::mem::size_of;

use crate::gl;
use crate::gl::types::*;
use crate::renderer::shader::{ShaderError, ShaderProgram, ShaderVersion};

const VERTEX: &str = include_str!("../../res/image.v.glsl");
const FRAGMENT: &str = include_str!("../../res/image.f.glsl");

/// One uploaded picture and what is needed to draw it.
///
/// It lives on texture unit 1, so the glyph atlas on unit 0 is left alone.
#[derive(Debug)]
pub struct ImageRenderer {
    program: ShaderProgram,
    opacity: GLint,
    position: GLuint,
    uv: GLuint,
    vao: GLuint,
    vbo: GLuint,
    texture: GLuint,
    size: (u32, u32),
}

impl ImageRenderer {
    /// `pixels` are RGBA, row by row from the top.
    pub fn new(
        shader_version: ShaderVersion,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<Self, ShaderError> {
        assert_eq!(pixels.len(), width as usize * height as usize * 4);
        let program = ShaderProgram::new(shader_version, None, VERTEX, FRAGMENT)?;
        let opacity = program.get_uniform_location(c"opacity")?;
        let sampler = program.get_uniform_location(c"image")?;
        let attribute = |name: &CStr| unsafe {
            gl::GetAttribLocation(program.id(), name.as_ptr()) as GLuint
        };
        let (position, uv) = (attribute(c"aPos"), attribute(c"aUv"));

        let (mut vao, mut vbo, mut texture) = (0, 0, 0);
        unsafe {
            gl::UseProgram(program.id());
            gl::Uniform1i(sampler, 1);
            gl::UseProgram(0);

            if matches!(shader_version, ShaderVersion::Glsl3) {
                gl::GenVertexArrays(1, &mut vao);
            }
            gl::GenBuffers(1, &mut vbo);

            gl::GenTextures(1, &mut texture);
            gl::ActiveTexture(gl::TEXTURE1);
            gl::BindTexture(gl::TEXTURE_2D, texture);
            gl::PixelStorei(gl::UNPACK_ALIGNMENT, 1);
            gl::TexImage2D(
                gl::TEXTURE_2D,
                0,
                gl::RGBA as i32,
                width as i32,
                height as i32,
                0,
                gl::RGBA,
                gl::UNSIGNED_BYTE,
                pixels.as_ptr().cast(),
            );
            // Clamping without mipmaps works for any size on GLES2.
            for (name, value) in [
                (gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE),
                (gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE),
                (gl::TEXTURE_MIN_FILTER, gl::LINEAR),
                (gl::TEXTURE_MAG_FILTER, gl::LINEAR),
            ] {
                gl::TexParameteri(gl::TEXTURE_2D, name, value as i32);
            }
            gl::ActiveTexture(gl::TEXTURE0);
        }

        Ok(Self { program, opacity, position, uv, vao, vbo, texture, size: (width, height) })
    }

    /// Cover a window of the given size, cropping what does not fit.
    pub fn draw(&self, width: f32, height: f32, opacity: f32) {
        let image_ratio = self.size.0 as f32 / self.size.1 as f32;
        let ratio = width / height.max(1.);
        let (du, dv) = if ratio > image_ratio {
            (0., (1. - image_ratio / ratio) / 2.)
        } else {
            ((1. - ratio / image_ratio) / 2., 0.)
        };
        #[rustfmt::skip]
        let vertices: [f32; 16] = [
            -1.,  1., du,      dv,
            -1., -1., du,      1. - dv,
             1.,  1., 1. - du, dv,
             1., -1., 1. - du, 1. - dv,
        ];
        let stride = (4 * size_of::<f32>()) as i32;

        unsafe {
            gl::Viewport(0, 0, width as i32, height as i32);
            gl::BlendFuncSeparate(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA, gl::ZERO, gl::ONE);
            gl::UseProgram(self.program.id());
            gl::Uniform1f(self.opacity, opacity);
            if self.vao != 0 {
                gl::BindVertexArray(self.vao);
            }
            gl::BindBuffer(gl::ARRAY_BUFFER, self.vbo);
            gl::BufferData(
                gl::ARRAY_BUFFER,
                std::mem::size_of_val(&vertices) as isize,
                vertices.as_ptr().cast(),
                gl::STREAM_DRAW,
            );
            for (location, offset) in [(self.position, 0), (self.uv, 2 * size_of::<f32>())] {
                gl::VertexAttribPointer(
                    location,
                    2,
                    gl::FLOAT,
                    gl::FALSE,
                    stride,
                    offset as *const std::ffi::c_void,
                );
                gl::EnableVertexAttribArray(location);
            }
            gl::ActiveTexture(gl::TEXTURE1);
            gl::BindTexture(gl::TEXTURE_2D, self.texture);
            gl::DrawArrays(gl::TRIANGLE_STRIP, 0, 4);

            gl::ActiveTexture(gl::TEXTURE0);
            gl::DisableVertexAttribArray(self.position);
            gl::DisableVertexAttribArray(self.uv);
            gl::BindBuffer(gl::ARRAY_BUFFER, 0);
            if self.vao != 0 {
                gl::BindVertexArray(0);
            }
            gl::UseProgram(0);
            gl::BlendFunc(gl::SRC1_COLOR, gl::ONE_MINUS_SRC1_COLOR);
        }
    }
}

impl Drop for ImageRenderer {
    fn drop(&mut self) {
        unsafe {
            gl::DeleteTextures(1, &self.texture);
            gl::DeleteBuffers(1, &self.vbo);
            if self.vao != 0 {
                gl::DeleteVertexArrays(1, &self.vao);
            }
        }
    }
}
