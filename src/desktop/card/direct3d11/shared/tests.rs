//! Exercise layout checks and the keyed mutex protocol without a GPU.
use super::*;

const NV12: Desc = [1920, 1080, 1, 1, 103, 1, 0, 0, 8, 0, 0x900];
const SIZE: Size = (1920, 1080);

#[test]
fn view_formats_must_match_frame_precision() {
    let mut wide = NV12;
    wide[4] = 104;
    assert_eq!(formats(NV12, SIZE, 8).unwrap(), [61, 49]);
    assert_eq!(formats(wide, SIZE, 10).unwrap(), [56, 35]);
    assert!(formats(wide, SIZE, 8).is_err());
    assert!(formats(NV12, SIZE, 10).is_err());
    assert!(formats(wide, SIZE, 12).is_err());
}

#[test]
fn reject_arrays_padding_odd_geometry_and_mappable_shared_surfaces() {
    let bad = [0, 720, 2, 3, 28, 4, 1, 3, 0, 0x20000, 0x800];
    for (field, value) in bad.into_iter().enumerate() {
        let mut desc = NV12;
        desc[field] = value;
        assert!(formats(desc, SIZE, 8).is_err(), "field {field}");
    }
    for (w, h) in [(0, 0), (1921, 1080), (1920, 1079)] {
        let mut desc = NV12;
        desc[..2].copy_from_slice(&[w, h]);
        assert!(formats(desc, (w as usize, h as usize), 8).is_err());
    }
}

#[test]
fn null_success_is_an_import_failure() {
    assert!(object(|_| 0, "open").is_err());
    assert!(object(|_| -1, "open").is_err());
}

#[derive(Debug, PartialEq)]
enum Operation {
    Acquire(u64, u32),
    Unlock(u64),
    Release,
}

#[repr(C)]
struct Probe {
    vtable: *const Pointer,
    result: i32,
    calls: Vec<Operation>,
}

unsafe extern "system" fn release(ptr: Pointer) -> u32 {
    // SAFETY: exercise supplies the live probe for the whole COM call.
    unsafe { &mut *ptr.cast::<Probe>() }
        .calls
        .push(Operation::Release);
    0
}

unsafe extern "system" fn acquire(ptr: Pointer, key: u64, wait: u32) -> i32 {
    // SAFETY: exercise supplies the live probe for the whole COM call.
    let probe = unsafe { &mut *ptr.cast::<Probe>() };
    probe.calls.push(Operation::Acquire(key, wait));
    probe.result
}

unsafe extern "system" fn unlock(ptr: Pointer, key: u64) -> i32 {
    // SAFETY: exercise supplies the live probe for the whole COM call.
    let probe = unsafe { &mut *ptr.cast::<Probe>() };
    probe.calls.push(Operation::Unlock(key));
    0
}

fn exercise(result: i32) -> (bool, Vec<Operation>) {
    let mut slots = [null_mut(); 10];
    slots[2] = release as Pointer;
    slots[8] = acquire as Pointer;
    slots[9] = unlock as Pointer;
    let mut probe = Probe {
        vtable: slots.as_ptr(),
        result,
        calls: vec![],
    };
    let object = Object(std::ptr::from_mut(&mut probe).cast());
    let access = Access::acquire(object);
    let held = access.is_ok();
    drop(access);
    (held, probe.calls)
}

#[test]
fn acquire_never_waits_or_unlocks_on_timeout_abandonment_or_device_loss() {
    use Operation::*;
    for status in [258, 128, 0x887a0005_u32 as i32] {
        assert_eq!(exercise(status), (false, vec![Acquire(1, 0), Release]));
    }
    let success = vec![Acquire(1, 0), Unlock(1), Release];
    assert_eq!(exercise(0), (true, success));
}
