//! Adaptive probabilities of one frame (section 8.3 of the specification).
use super::cdf_tables::*;

/// Adaptation counters are the last element of every innermost array.
trait Counters {
    fn reset(&mut self);
}
impl<const N: usize> Counters for [u16; N] {
    fn reset(&mut self) {
        self[N - 1] = 0;
    }
}
impl<T: Counters, const N: usize> Counters for [T; N] {
    fn reset(&mut self) {
        self.iter_mut().for_each(T::reset);
    }
}
macro_rules! contexts {
    ($(#[$doc:meta])* $name:ident($q:ident) { $($field:ident: $kind:ty = $value:expr,)* }) => {
        $(#[$doc])*
        #[derive(Clone)]
        pub struct $name {
            $(pub $field: $kind,)*
        }
        impl $name {
            fn new($q: usize) -> Self {
                Self { $($field: $value,)* }
            }
        }
        impl Counters for $name {
            fn reset(&mut self) {
                $(self.$field.reset();)*
            }
        }
    };
}
contexts! {
    /// Motion vector differences; the last index of most fields is the component.
    MvCdfs(_q) {
        class0_hp: [[u16; 3]; 2] = [MV_CLASS0_HP; 2],
        hp: [[u16; 3]; 2] = [MV_HP; 2],
        sign: [[u16; 3]; 2] = [MV_SIGN; 2],
        bit: [[[u16; 3]; 10]; 2] = [MV_BIT; 2],
        class0_bit: [[u16; 3]; 2] = [MV_CLASS0_BIT; 2],
        joint: [u16; 5] = MV_JOINT,
        class: [[u16; 12]; 2] = MV_CLASS,
        class0_fr: [[[u16; 5]; 2]; 2] = MV_CLASS0_FR,
        fr: [[u16; 5]; 2] = MV_FR,
    }
}
contexts! {
    /// Every table of a frame.
    Cdfs(q) {
        intra_frame_y_mode: [[[u16; 14]; 5]; 5] = INTRA_FRAME_Y_MODE,
        y_mode: [[u16; 14]; 4] = Y_MODE,
        uv_mode_cfl_not_allowed: [[u16; 14]; 13] = UV_MODE_CFL_NOT_ALLOWED,
        uv_mode_cfl_allowed: [[u16; 15]; 13] = UV_MODE_CFL_ALLOWED,
        angle_delta: [[u16; 8]; 8] = ANGLE_DELTA,
        intrabc: [u16; 3] = INTRABC,
        partition_w8: [[u16; 5]; 4] = PARTITION_W8,
        partition_w16: [[u16; 11]; 4] = PARTITION_W16,
        partition_w32: [[u16; 11]; 4] = PARTITION_W32,
        partition_w64: [[u16; 11]; 4] = PARTITION_W64,
        partition_w128: [[u16; 9]; 4] = PARTITION_W128,
        tx_8x8: [[u16; 3]; 3] = TX_8X8,
        tx_16x16: [[u16; 4]; 3] = TX_16X16,
        tx_32x32: [[u16; 4]; 3] = TX_32X32,
        tx_64x64: [[u16; 4]; 3] = TX_64X64,
        txfm_split: [[u16; 3]; 21] = TXFM_SPLIT,
        filter_intra_mode: [u16; 6] = FILTER_INTRA_MODE,
        filter_intra: [[u16; 3]; 22] = FILTER_INTRA,
        segment_id: [[u16; 9]; 3] = SEGMENT_ID,
        segment_id_predicted: [[u16; 3]; 3] = SEGMENT_ID_PREDICTED,
        new_mv: [[u16; 3]; 6] = NEW_MV,
        zero_mv: [[u16; 3]; 2] = ZERO_MV,
        ref_mv: [[u16; 3]; 6] = REF_MV,
        drl_mode: [[u16; 3]; 3] = DRL_MODE,
        is_inter: [[u16; 3]; 4] = IS_INTER,
        comp_mode: [[u16; 3]; 5] = COMP_MODE,
        skip_mode: [[u16; 3]; 3] = SKIP_MODE,
        skip: [[u16; 3]; 3] = SKIP,
        comp_ref: [[[u16; 3]; 3]; 3] = COMP_REF,
        comp_bwd_ref: [[[u16; 3]; 2]; 3] = COMP_BWD_REF,
        single_ref: [[[u16; 3]; 6]; 3] = SINGLE_REF,
        compound_mode: [[u16; 9]; 8] = COMPOUND_MODE,
        interp_filter: [[u16; 4]; 16] = INTERP_FILTER,
        motion_mode: [[u16; 4]; 22] = MOTION_MODE,
        palette_y_size: [[u16; 8]; 7] = PALETTE_Y_SIZE,
        palette_uv_size: [[u16; 8]; 7] = PALETTE_UV_SIZE,
        palette_size_2_y_color: [[u16; 3]; 5] = PALETTE_SIZE_2_Y_COLOR,
        palette_size_3_y_color: [[u16; 4]; 5] = PALETTE_SIZE_3_Y_COLOR,
        palette_size_4_y_color: [[u16; 5]; 5] = PALETTE_SIZE_4_Y_COLOR,
        palette_size_5_y_color: [[u16; 6]; 5] = PALETTE_SIZE_5_Y_COLOR,
        palette_size_6_y_color: [[u16; 7]; 5] = PALETTE_SIZE_6_Y_COLOR,
        palette_size_7_y_color: [[u16; 8]; 5] = PALETTE_SIZE_7_Y_COLOR,
        palette_size_8_y_color: [[u16; 9]; 5] = PALETTE_SIZE_8_Y_COLOR,
        palette_size_2_uv_color: [[u16; 3]; 5] = PALETTE_SIZE_2_UV_COLOR,
        palette_size_3_uv_color: [[u16; 4]; 5] = PALETTE_SIZE_3_UV_COLOR,
        palette_size_4_uv_color: [[u16; 5]; 5] = PALETTE_SIZE_4_UV_COLOR,
        palette_size_5_uv_color: [[u16; 6]; 5] = PALETTE_SIZE_5_UV_COLOR,
        palette_size_6_uv_color: [[u16; 7]; 5] = PALETTE_SIZE_6_UV_COLOR,
        palette_size_7_uv_color: [[u16; 8]; 5] = PALETTE_SIZE_7_UV_COLOR,
        palette_size_8_uv_color: [[u16; 9]; 5] = PALETTE_SIZE_8_UV_COLOR,
        palette_y_mode: [[[u16; 3]; 3]; 7] = PALETTE_Y_MODE,
        palette_uv_mode: [[u16; 3]; 2] = PALETTE_UV_MODE,
        delta_q: [u16; 5] = DELTA_Q,
        delta_lf: [u16; 5] = DELTA_LF,
        intra_tx_type_set1: [[[u16; 8]; 13]; 2] = INTRA_TX_TYPE_SET1,
        intra_tx_type_set2: [[[u16; 6]; 13]; 3] = INTRA_TX_TYPE_SET2,
        inter_tx_type_set1: [[u16; 17]; 2] = INTER_TX_TYPE_SET1,
        inter_tx_type_set2: [u16; 13] = INTER_TX_TYPE_SET2,
        inter_tx_type_set3: [[u16; 3]; 4] = INTER_TX_TYPE_SET3,
        compound_idx: [[u16; 3]; 6] = COMPOUND_IDX,
        comp_group_idx: [[u16; 3]; 6] = COMP_GROUP_IDX,
        compound_type: [[u16; 3]; 22] = COMPOUND_TYPE,
        inter_intra: [[u16; 3]; 3] = INTER_INTRA,
        inter_intra_mode: [[u16; 5]; 3] = INTER_INTRA_MODE,
        wedge_index: [[u16; 17]; 22] = WEDGE_INDEX,
        wedge_inter_intra: [[u16; 3]; 22] = WEDGE_INTER_INTRA,
        use_obmc: [[u16; 3]; 22] = USE_OBMC,
        comp_ref_type: [[u16; 3]; 5] = COMP_REF_TYPE,
        uni_comp_ref: [[[u16; 3]; 3]; 3] = UNI_COMP_REF,
        cfl_sign: [u16; 9] = CFL_SIGN,
        cfl_alpha: [[u16; 17]; 6] = CFL_ALPHA,
        use_wiener: [u16; 3] = USE_WIENER,
        use_sgrproj: [u16; 3] = USE_SGRPROJ,
        restoration_type: [u16; 4] = RESTORATION_TYPE,
        txb_skip: [[[u16; 3]; 13]; 5] = TXB_SKIP[q],
        eob_pt_16: [[[u16; 6]; 2]; 2] = EOB_PT_16[q],
        eob_pt_32: [[[u16; 7]; 2]; 2] = EOB_PT_32[q],
        eob_pt_64: [[[u16; 8]; 2]; 2] = EOB_PT_64[q],
        eob_pt_128: [[[u16; 9]; 2]; 2] = EOB_PT_128[q],
        eob_pt_256: [[[u16; 10]; 2]; 2] = EOB_PT_256[q],
        eob_pt_512: [[u16; 11]; 2] = EOB_PT_512[q],
        eob_pt_1024: [[u16; 12]; 2] = EOB_PT_1024[q],
        eob_extra: [[[[u16; 3]; 9]; 2]; 5] = EOB_EXTRA[q],
        dc_sign: [[[u16; 3]; 3]; 2] = DC_SIGN[q],
        coeff_base_eob: [[[[u16; 4]; 4]; 2]; 5] = COEFF_BASE_EOB[q],
        coeff_base: [[[[u16; 5]; 42]; 2]; 5] = COEFF_BASE[q],
        coeff_br: [[[[u16; 5]; 21]; 2]; 5] = COEFF_BR[q],
        delta_lf_multi: [[u16; 5]; 4] = [DELTA_LF; 4],
        mv: [MvCdfs; 2] = [MvCdfs::new(q), MvCdfs::new(q)],
    }
}
impl Cdfs {
    /// Default probabilities for a frame quantiser index.
    pub fn default_for(q: usize) -> Box<Self> {
        Box::new(Self::new(
            (q > 20) as usize + (q > 60) as usize + (q > 120) as usize,
        ))
    }
    /// A copy ready to be adapted by another frame.
    pub fn restart(&self) -> Box<Self> {
        let mut c = Box::new(self.clone());
        c.reset();
        c
    }
}
