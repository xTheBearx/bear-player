//! AV1 default probabilities (section 9.4), ending each CDF with its adaptation counter.

mod defaults;
mod intra;
pub use intra::*;
mod motion;
pub use motion::*;
mod prediction;
pub use prediction::*;
mod skip;
pub use skip::*;
mod extra;
pub use extra::*;
mod end;
pub use end::*;
mod sign;
pub use sign::*;
mod base;
pub use base::COEFF_BASE;
mod range;
pub use range::COEFF_BR;

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn coefficient_defaults_preserve_every_context() {
        // The three unpacked tables from 1dbd9d0, in specification order.
        // Include unused entries and counters, independent of host byte order.
        let mut digest = Sha256::new();
        for table in [
            COEFF_BASE
                .as_flattened()
                .as_flattened()
                .as_flattened()
                .as_flattened(),
            COEFF_BR
                .as_flattened()
                .as_flattened()
                .as_flattened()
                .as_flattened(),
            EOB_EXTRA
                .as_flattened()
                .as_flattened()
                .as_flattened()
                .as_flattened(),
        ] {
            for value in table {
                digest.update(value.to_le_bytes());
            }
        }
        assert_eq!(
            format!("{:x}", digest.finalize()),
            "c3c61ec9edceebad7d1958a68ff6a17d5c6dbf83c15f3a0bd42daa159fe82382"
        );
    }

    #[test]
    fn coefficient_context_offset_by_transform_and_position() {
        use super::super::tables::COEFF_BASE_CTX_OFFSET;
        // Original context offsets, including unused 4-sample edges.
        let bytes = COEFF_BASE_CTX_OFFSET.as_flattened().as_flattened();
        assert_eq!(
            format!("{:x}", Sha256::digest(bytes)),
            "ab08fe8338c76faa687b93c1969ca001e4df54e7b5c37b892c03cb5c988c5905"
        );
    }
}
