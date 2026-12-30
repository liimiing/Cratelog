//! GPU worker. One outstanding frame, no unbounded queue during resizes.
use super::Scene;
use glow::{self as gl, HasContext};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
pub struct Renderer {
    pub send: SyncSender<Scene>,
    pub frames: Receiver<Result<crate::FrameImage, String>>,
}
impl Renderer {
    pub fn new() -> Self {
        let (send, jobs) = sync_channel(1);
        let (out, frames) = sync_channel(1);
        std::thread::spawn(move || {
            if let Err(e) = run(jobs, &out) {
                let _ = out.send(Err(e));
            }
        });
        Self { send, frames }
    }
}
const VERTEX: &str = "#version 330 core
void main(){vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2); gl_Position=vec4(p*2.-1.,0.,1.);}";
fn cover(path: &str, pending: bool) -> image::RgbaImage {
    let mut im = image::ImageReader::open(path)
        .ok()
        .and_then(|r| r.with_guessed_format().ok())
        .and_then(|r| r.decode().ok())
        .map(|im| {
            im.resize_to_fill(512, 512, image::imageops::FilterType::Triangle)
                .into_rgba8()
        })
        .unwrap_or_else(|| {
            if pending {
                let mut im = image::RgbaImage::from_pixel(512, 512, image::Rgba([32, 36, 40, 255]));
                if let Ok(logo) = image::load_from_memory(include_bytes!("../assets/cratelog.png"))
                {
                    image::imageops::overlay(
                        &mut im,
                        &logo.thumbnail(384, 384).into_rgba8(),
                        64,
                        64,
                    );
                }
                im
            } else {
                image::RgbaImage::from_pixel(1, 1, image::Rgba([189, 105, 45, 255]))
            }
        });
    image::imageops::flip_vertical_in_place(&mut im);
    im
}
fn run(
    jobs: Receiver<Scene>,
    out: &SyncSender<Result<crate::FrameImage, String>>,
) -> Result<(), String> {
    let (_surface, g) = crate::surface::open()?;
    // All GL resources die with this dedicated context. No GL handles cross threads.
    unsafe {
        let program = g.create_program()?;
        for (kind, source) in [
            (gl::VERTEX_SHADER, VERTEX),
            (gl::FRAGMENT_SHADER, include_str!("deck.frag")),
        ] {
            let s = g.create_shader(kind)?;
            g.shader_source(s, source);
            g.compile_shader(s);
            if !g.get_shader_compile_status(s) {
                return Err(g.get_shader_info_log(s));
            }
            g.attach_shader(program, s);
            g.delete_shader(s);
        }
        g.link_program(program);
        if !g.get_program_link_status(program) {
            return Err(g.get_program_info_log(program));
        }
        g.use_program(Some(program));
        g.bind_vertex_array(Some(g.create_vertex_array()?));
        let loc = |name: &str| g.get_uniform_location(program, name);
        let bind = |unit: u32, t| {
            g.active_texture(gl::TEXTURE0 + unit);
            g.bind_texture(gl::TEXTURE_2D, Some(t));
        };
        let upload = |unit, t, img: image::RgbaImage| {
            bind(unit, t);
            g.tex_image_2d(
                gl::TEXTURE_2D,
                0,
                gl::RGBA8 as i32,
                img.width() as _,
                img.height() as _,
                0,
                gl::RGBA,
                gl::UNSIGNED_BYTE,
                gl::PixelUnpackData::Slice(Some(img.as_raw())),
            );
            for param in [gl::TEXTURE_MIN_FILTER, gl::TEXTURE_MAG_FILTER] {
                g.tex_parameter_i32(gl::TEXTURE_2D, param, gl::LINEAR as _);
            }
        };
        let textures = [
            g.create_texture()?,
            g.create_texture()?,
            g.create_texture()?,
            g.create_texture()?,
        ];
        for (i, key) in ["cover", "panel", "pending_cover", "pending_spine"]
            .iter()
            .enumerate()
        {
            g.uniform_1_i32(loc(key).as_ref(), i as i32);
        }
        upload(
            1,
            textures[1],
            image::load_from_memory(include_bytes!("../assets/deck-panel.png"))
                .map_err(|e| e.to_string())?
                .flipv()
                .into_rgba8(),
        );
        upload(
            3,
            textures[3],
            image::RgbaImage::from_pixel(1, 1, image::Rgba([220, 213, 192, 255])),
        );
        let buffers = [g.create_framebuffer()?, g.create_framebuffer()?];
        let targets = [g.create_texture()?, g.create_texture()?];
        let mut size = (0, 0);
        let mut paths = [None, None];
        let mut cover_version = 0;
        for s in jobs {
            if cover_version != s.cover_version {
                paths[0] = None;
                cover_version = s.cover_version;
            }
            for (i, (unit, path)) in [(0, s.cover), (2, s.pending)].into_iter().enumerate() {
                if paths[i].as_ref() != Some(&path) {
                    upload(unit, textures[unit as usize], cover(&path, i == 1));
                    paths[i] = Some(path);
                }
            }
            let (w, h) = s.size;
            if size != s.size {
                for i in 0..2 {
                    let k = 2 - i as i32;
                    g.bind_framebuffer(gl::FRAMEBUFFER, Some(buffers[i]));
                    bind(4, targets[i]);
                    g.tex_image_2d(
                        gl::TEXTURE_2D,
                        0,
                        gl::RGBA8 as _,
                        w * k,
                        h * k,
                        0,
                        gl::RGBA,
                        gl::UNSIGNED_BYTE,
                        gl::PixelUnpackData::Slice(None),
                    );
                    g.framebuffer_texture_2d(
                        gl::FRAMEBUFFER,
                        gl::COLOR_ATTACHMENT0,
                        gl::TEXTURE_2D,
                        Some(targets[i]),
                        0,
                    );
                    if g.check_framebuffer_status(gl::FRAMEBUFFER) != gl::FRAMEBUFFER_COMPLETE {
                        return Err("OpenGL framebuffer".into());
                    }
                }
                size = s.size;
            }
            g.bind_framebuffer(gl::FRAMEBUFFER, Some(buffers[0]));
            g.viewport(0, 0, w * 2, h * 2);
            g.uniform_2_f32(loc("resolution").as_ref(), (w * 2) as _, (h * 2) as _);
            for (name, val) in s.values {
                g.uniform_1_f32(loc(name).as_ref(), val);
            }
            g.uniform_2_f32_slice(loc("arm_direction").as_ref(), &s.direction.to_array());
            g.uniform_4_f32_slice(loc("strobe_phase").as_ref(), &s.strobe);
            g.uniform_3_f32_slice(loc("eye").as_ref(), &s.eye.to_array());
            g.uniform_3_f32_slice(loc("keys").as_ref(), &s.keys);
            g.uniform_3_f32_slice(loc("exchange_center").as_ref(), &s.center);
            g.draw_arrays(gl::TRIANGLES, 0, 3);
            g.bind_framebuffer(gl::DRAW_FRAMEBUFFER, Some(buffers[1]));
            g.blit_framebuffer(
                0,
                0,
                w * 2,
                h * 2,
                0,
                h,
                w,
                0,
                gl::COLOR_BUFFER_BIT,
                gl::LINEAR,
            );
            g.bind_framebuffer(gl::READ_FRAMEBUFFER, Some(buffers[1]));
            let mut bytes = vec![0; (w * h * 4) as usize];
            g.read_pixels(
                0,
                0,
                w,
                h,
                gl::BGRA,
                gl::UNSIGNED_BYTE,
                gl::PixelPackData::Slice(Some(&mut bytes)),
            );
            if out.send(Ok(crate::pixels(w as _, h as _, bytes))).is_err() {
                break;
            }
        }
    }
    Ok(())
}
