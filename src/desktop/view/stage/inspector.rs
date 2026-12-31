//! Decoder inspection captions, cropped macroblock grid and motion arrows.
use super::*;
use bear_player::{BlockInfo, FrameInfo};

fn caption(m: &Playback, frame: usize) -> String {
    if let Some(info) = &m.output.info {
        let ratio = (m.source.w * m.source.h * 3) as f64 / info.bytes.max(1) as f64;
        return format!(
            "#{}   {}   {} bit   {} bytes   {:.1}× RGB",
            frame, info.kind, info.depth, info.bytes, ratio
        );
    }
    format!(
        "#{}   {:.3} s   {} × {}   {:.3} fps",
        frame,
        m.timeline.start(frame, m.source.fps),
        m.source.w,
        m.source.h,
        m.source.fps
    )
}

impl Viewport<'_> {
    pub(super) fn inspect(&self, c: &mut WindowCanvas, area: Rect) {
        let (p, m, f) = (self.p, self.m, self.f);
        let mode = p.ui.inspector;
        if mode == 0 {
            return;
        }
        let frame = m.output.shown.unwrap_or_default();
        let desc = caption(m, frame);
        let mut detail = "No AVC block data for this picture".to_string();
        let x = area.x();
        let y = area.y();
        let w = area.width() as i32;
        let h = area.height() as i32;
        if let Some(info) = &m.output.info {
            if !p.ui.picture.aligned() {
                detail = "Reset picture geometry to align the overlay".into()
            } else if !info.blocks.is_empty() {
                detail = self.blocks(c, area, info);
            }
        }
        let baseline = y + (h - 46).max(0);
        fill(c, rect(x, baseline, w, 46), PANEL);
        label(c, &desc, ((x + 6, baseline + 3), w - 12), (f, 14., WHITE));
        label(c, &detail, ((x + 6, baseline + 24), w - 12), (f, 13., GOLD))
    }

    fn blocks(&self, c: &mut WindowCanvas, area: Rect, info: &FrameInfo) -> String {
        let (p, m) = (self.p, self.m);
        let grid = Grid {
            area,
            size: (m.source.w, m.source.h),
        };
        let mode = p.ui.inspector;
        let mut detail = summary(info, mode);
        for (i, block) in info.blocks.iter().enumerate() {
            let Some((cell, center)) = grid.cell(info, i) else {
                continue;
            };
            if mode == 3 {
                let q = (block.qp.clamp(0, 51) * 5) as u8;
                look::frame(c, cell, Color::RGB(q, 255 - q, 90))
            }

            if mode == 2 {
                grid.motion(c, center, block);
            }
            if cell.contains_point(p.ui.mouse) {
                look::frame(c, cell, WHITE);
                detail = describe(i, block);
            }
        }

        detail
    }
}
fn summary(info: &FrameInfo, mode: usize) -> String {
    let qp = info.blocks.iter().map(|v| v.qp as f64).sum::<f64>() / info.blocks.len() as f64;
    format!(
        "{} MBs   mean QP {:.1}   {}",
        info.blocks.len(),
        qp,
        ["", "Frame", "Motion L0 / L1", "QP grid"][mode]
    )
}
fn describe(i: usize, block: &BlockInfo) -> String {
    let mv = |m: Option<[i32; 2]>| {
        m.map_or_else(
            || "–".to_string(),
            |[u, v]| format!("{:.2},{:.2}", u as f64 / 4., v as f64 / 4.),
        )
    };
    format!(
        "MB {}   QP {}   {}   L0 {}   L1 {}",
        i,
        block.qp,
        if block.large { "8×8" } else { "4×4" },
        mv(block.motion[0]),
        mv(block.motion[1])
    )
}

struct Grid {
    area: Rect,
    size: Size,
}

fn scale(a: i32, size: i32, n: usize) -> i32 {
    (a as f64 * size as f64 / n as f64).round() as i32
}

impl Grid {
    fn cell(&self, info: &FrameInfo, i: usize) -> Option<(Rect, Extent)> {
        let area = self.area;
        let x = area.x();
        let y = area.y();
        let w = area.width() as i32;
        let h = area.height() as i32;
        let bx = (i % info.cols * 16) as i32 - info.crop[0] as i32;
        let by = (i / info.cols * 16) as i32 - info.crop[1] as i32;
        if bx >= self.size.0 as i32 || by >= self.size.1 as i32 || bx + 16 <= 0 || by + 16 <= 0 {
            return None;
        }
        let l = x + scale(bx.max(0), w, self.size.0);
        let t = y + scale(by.max(0), h, self.size.1);
        let r = x + scale((bx + 16).min(self.size.0 as i32), w, self.size.0);
        let b = y + scale((by + 16).min(self.size.1 as i32), h, self.size.1);
        let cell = rect(l, t, r - l, b - t);

        // Use the original projected edges for vectors even if a cell is
        // narrower than the minimum one-pixel rectangle hit by the mouse.
        Some((cell, ((l + r) / 2, (t + b) / 2)))
    }
    fn endpoint(&self, (a, z): Extent, [dx, dy]: [i32; 2]) -> Extent {
        let area = self.area;
        let x = area.x();
        let y = area.y();
        let w = area.width() as i32;
        let h = area.height() as i32;
        let u = (a + scale(dx, w, 4 * self.size.0)).clamp(x, x + w - 1);
        let v = (z + scale(dy, h, 4 * self.size.1)).clamp(y, y + h - 1);
        (u, v)
    }
    fn motion(&self, c: &mut WindowCanvas, center: Extent, block: &BlockInfo) {
        for (list, vector) in block.motion.iter().enumerate() {
            let Some(delta) = vector else {
                continue;
            };
            let end = self.endpoint(center, *delta);
            let color = if list == 0 {
                Color::RGB(58, 244, 239)
            } else {
                GOLD
            };
            look::line(c, center, end, color)
        }
    }
}

#[test]
fn cropped_grid_clips_edge_cells_and_quarter_pixel_vectors() {
    let info = FrameInfo {
        kind: "I",
        bytes: 1,
        depth: 8,
        cols: 4,
        crop: [8, 4],
        blocks: vec![],
    };
    let grid = Grid {
        area: rect(10, 20, 96, 64),
        size: (48, 32),
    };
    assert_eq!(grid.cell(&info, 0), Some((rect(10, 20, 16, 24), (18, 32))));
    assert_eq!(grid.cell(&info, 11), Some((rect(90, 76, 16, 8), (98, 80))));
    assert!(grid.cell(&info, 12).is_none());
    assert_eq!(grid.endpoint((18, 32), [5, -7]), (21, 28));
    assert_eq!(grid.endpoint((98, 80), [32, -200]), (105, 20));
}
