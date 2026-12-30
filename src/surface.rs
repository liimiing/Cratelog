// The GL context is owned solely by the offscreen render thread.
#[cfg(windows)]
mod platform {
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Foundation::HWND,
        Graphics::{Gdi::*, OpenGL::*},
        System::LibraryLoader::*,
        UI::WindowsAndMessaging::*,
    };
    pub struct Surface(HWND, HDC, HGLRC);
    impl Drop for Surface {
        fn drop(&mut self) {
            unsafe {
                if !self.2.is_null() {
                    wglMakeCurrent(null_mut(), null_mut());
                    wglDeleteContext(self.2);
                }
                if !self.1.is_null() {
                    ReleaseDC(self.0, self.1);
                }
                if !self.0.is_null() {
                    DestroyWindow(self.0);
                }
            }
        }
    }
    pub fn open() -> Result<(Surface, glow::Context), String> {
        unsafe {
            let h = CreateWindowExW(
                0,
                windows_sys::core::w!("STATIC"),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            );
            if h.is_null() {
                return Err("GL window".into());
            }
            let mut surface = Surface(h, GetDC(h), null_mut());
            let dc = surface.1;
            let fmt = PIXELFORMATDESCRIPTOR {
                nSize: size_of::<PIXELFORMATDESCRIPTOR>() as _,
                nVersion: 1,
                dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL,
                iPixelType: PFD_TYPE_RGBA,
                cColorBits: 32,
                ..Default::default()
            };
            let id = ChoosePixelFormat(dc, &fmt);
            if id == 0 || SetPixelFormat(dc, id, &fmt) == 0 {
                return Err("GL pixel format".into());
            }
            surface.2 = wglCreateContext(dc);
            if surface.2.is_null() || wglMakeCurrent(dc, surface.2) == 0 {
                return Err("WGL context".into());
            }
            let module = GetModuleHandleA(c"opengl32.dll".as_ptr().cast());
            let gl = glow::Context::from_loader_function_cstr(|s| {
                let p = s.as_ptr().cast();
                wglGetProcAddress(p)
                    .or_else(|| GetProcAddress(module, p))
                    .map_or(std::ptr::null(), |f| f as *const _)
            });
            Ok((surface, gl))
        }
    }
}
#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    #[link(name = "OpenGL", kind = "framework")]
    unsafe extern "C" {
        fn CGLChoosePixelFormat(a: *const i32, p: *mut Handle, n: *mut i32) -> i32;
        fn CGLCreateContext(p: Handle, share: Handle, out: *mut Handle) -> i32;
        fn CGLReleasePixelFormat(p: Handle);
        fn CGLSetCurrentContext(h: Handle) -> i32;
        fn CGLReleaseContext(h: Handle);
        fn dlsym(h: Handle, n: *const i8) -> *const c_void;
    }
    pub struct Surface(Handle);
    impl Drop for Surface {
        fn drop(&mut self) {
            unsafe {
                CGLSetCurrentContext(std::ptr::null_mut());
                CGLReleaseContext(self.0);
            }
        }
    }
    pub fn open() -> Result<(Surface, glow::Context), String> {
        unsafe {
            let mut p = std::ptr::null_mut();
            let mut h = p;
            let mut n = 0;
            if CGLChoosePixelFormat([99, 0x4100, 73, 0].as_ptr(), &mut p, &mut n) != 0
                || p.is_null()
            {
                return Err("CGL pixel format".into());
            }
            let status = CGLCreateContext(p, std::ptr::null_mut(), &mut h);
            CGLReleasePixelFormat(p);
            if status != 0 || h.is_null() {
                return Err("CGL context".into());
            }
            let surface = Surface(h);
            if CGLSetCurrentContext(h) != 0 {
                return Err("CGL binding".into());
            }
            Ok((
                surface,
                glow::Context::from_loader_function_cstr(|s| dlsym(-2isize as Handle, s.as_ptr())),
            ))
        }
    }
}
#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    pub fn open() -> Result<((), glow::Context), String> {
        Err("No offscreen GL backend for this platform".into())
    }
}
pub use platform::open;
