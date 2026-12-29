/// Compile a function once for the baseline target and once with AVX2, and
/// choose between them at run time. Both versions share the same safe body,
/// so the results cannot differ.
macro_rules! wide {
    ($(#[$meta:meta])* $vis:vis fn $name:ident $(<$(const $g:ident: $gt:ty),*>)?
     ($($a:ident: $ty:ty),* $(,)?) $body:block) => {
        $(#[$meta])*
        #[allow(clippy::too_many_arguments)]
        $vis fn $name $(<$(const $g: $gt),*>)? ($($a: $ty),*) {
            #[inline(always)]
            #[allow(clippy::too_many_arguments)]
            fn plain $(<$(const $g: $gt),*>)? ($($a: $ty),*) $body
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                #[allow(clippy::too_many_arguments)]
                fn avx2 $(<$(const $g: $gt),*>)? ($($a: $ty),*) {
                    plain $(::<$($g),*>)? ($($a),*)
                }
                if is_x86_feature_detected!("avx2") {
                    // The feature was detected and the body is safe code.
                    #[allow(unsafe_code, clippy::let_unit_value)]
                    let done = unsafe { avx2 $(::<$($g),*>)? ($($a),*) };
                    return done;
                }
            }
            plain $(::<$($g),*>)? ($($a),*)
        }
    };
}
