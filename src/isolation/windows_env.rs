//! Build the Windows decoder's explicit UTF-16 environment block.
use std::io;

pub(super) const INPUT: &str = "BEAR_DECODER_INPUT";

type Block = io::Result<Vec<u16>>;

/// Windows uses LOCALAPPDATA to prepare the AppContainer profile.
/// Keep the list sorted and never copy the parent's environment wholesale.
pub(super) fn block(handle: usize, local: &[u16], root: &[u16]) -> Block {
    let first = format!("{INPUT}={handle}\0");
    let mut env: Vec<_> = first.encode_utf16().collect();
    for (key, path) in [("LOCALAPPDATA", local), ("SystemRoot", root)] {
        if path.is_empty() || path.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Missing or invalid decoder environment path {key}"),
            ));
        }
        env.extend(key.encode_utf16());
        env.push(b'=' as u16);
        env.extend_from_slice(path);
        env.push(0);
    }
    env.push(0);
    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_handle_and_two_windows_paths_reach_the_worker() {
        let local = r"C:\Users\Renée 熊\AppData\Local";
        let root = r"C:\Windows";
        let wide = |path: &str| path.encode_utf16().collect::<Vec<_>>();
        let env = block(42, &wide(local), &wide(root)).unwrap();
        let expected = format!(
            "BEAR_DECODER_INPUT=42\0LOCALAPPDATA={local}\0\
             SystemRoot={root}\0\0"
        );
        assert_eq!(env, wide(&expected));
    }

    #[test]
    fn missing_or_malformed_paths_cannot_add_environment_entries() {
        for invalid in [&[][..], &[65, 0, 66]] {
            let err = block(7, invalid, &[67]).unwrap_err();
            assert!(err.to_string().contains("LOCALAPPDATA"));
            assert!(block(7, &[67], invalid).is_err());
        }
    }
}
