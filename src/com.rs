//! What the interfaces of Direct3D have in common.
#![doc(hidden)]
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};
pub type Pointer = *mut c_void;
#[link(name = "kernel32")]
unsafe extern "system" {
    pub(crate) fn LoadLibraryExW(name: *const u16, file: Pointer, flags: u32) -> Pointer;
    pub(crate) fn GetProcAddress(module: Pointer, name: *const c_char) -> Pointer;
}
type Compile = unsafe extern "system" fn(
    *const u8,
    usize,
    *const c_char,
    *const c_void,
    *const c_void,
    *const c_char,
    *const c_char,
    u32,
    u32,
    *mut Pointer,
    *mut Pointer,
) -> i32;
/// Call a method of an interface by its number in the headers of
/// Windows.
#[macro_export]
macro_rules! com_call {
    ($object:expr, $number:literal $(, $value:expr => $type:ty)* ; $result:ty) => {{
        let object: $crate::com::Pointer = $object;
        let table = *(object as *const *const $crate::com::Pointer);
        let method = std::mem::transmute::<
            $crate::com::Pointer,
            unsafe extern "system" fn($crate::com::Pointer $(, $type)*) -> $result,
        >(*table.add($number));
        method(object $(, $value)*)
    }};
    ($object:expr, $number:literal $(, $value:expr => $type:ty)*) => {
        call!($object, $number $(, $value => $type)* ; i32)
    };
}
/// A counted reference.
pub struct Object(pub Pointer);
// SAFETY: the interfaces used here may be called from any thread, one at a
// time.
unsafe impl Send for Object {}
impl Drop for Object {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: this owns one reference. Release is number 2.
            unsafe { com_call!(self.0, 2; u32) };
        }
    }
}
pub fn good(result: i32, what: &str) -> Result<(), String> {
    if result < 0 {
        return Err(format!("Direct3D cannot {what} ({result:#x})"));
    }
    Ok(())
}
/// Compile a program with the function `main` for a kind such as ps_3_0.
fn compiler() -> Result<Compile, String> {
    let name: Vec<u16> = "d3dcompiler_47.dll\0".encode_utf16().collect();
    // SAFETY: a file of the system with a documented function. The module
    // is never unloaded.
    unsafe {
        let module = LoadLibraryExW(name.as_ptr(), null_mut(), 0x800);
        if module.is_null() {
            return Err("Windows has no compiler for programs".into());
        }
        let f = GetProcAddress(module, c"D3DCompile".as_ptr());
        if f.is_null() {
            return Err("Windows has no compiler for programs".into());
        }
        Ok(std::mem::transmute::<Pointer, Compile>(f))
    }
}
pub fn compile(text: &str, kind: &CStr) -> Result<Object, String> {
    let f = compiler()?;
    // SAFETY: D3DCompile receives live source, entry point and COM output pointers.
    unsafe {
        let (mut code, mut errors) = (Object(null_mut()), Object(null_mut()));
        let result = f(
            text.as_ptr(),
            text.len(),
            null(),
            null(),
            null(),
            c"main".as_ptr(),
            kind.as_ptr(),
            0,
            0,
            &mut code.0,
            &mut errors.0,
        );
        if result < 0 && !errors.0.is_null() {
            // It ends with a zero.
            let text = com_call!(errors.0, 3; *const c_char);
            let text = CStr::from_ptr(text).to_string_lossy();
            return Err(format!("Direct3D: {}", text.trim()));
        }
        good(result, "compile the program")?;
        Ok(code)
    }
}
