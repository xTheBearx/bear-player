//! Map subpictures and tiles to slices in tree-block traversal order.
use super::*;

/// Tiles, slices and subpictures of a picture in tree blocks.
#[derive(Default, Clone, Debug)]
pub struct Layout {
    pub cols: usize,
    pub rows: usize,
    /// First tree block column or row of the tile of each column or row, with
    /// one more entry past the end.
    pub left: Vec<usize>,
    pub top: Vec<usize>,
    /// Boundaries of tiles, including the size of the picture.
    pub col_edges: Vec<usize>,
    pub row_edges: Vec<usize>,
    /// Tree blocks of every rectangular slice.
    pub slices: Vec<Vec<u32>>,
    /// Slices of every subpicture.
    pub inside: Vec<Vec<usize>>,
    pub rectangles: bool,
}
fn edges(sizes: &[usize]) -> Vec<usize> {
    let mut at = 0;
    let mut list = vec![0];
    for n in sizes {
        at += n;
        list.push(at)
    }
    list
}
impl Layout {
    pub fn new(s: &Sequence, p: &Parameters) -> Option<Self> {
        let (cols, rows) = (p.w.div_ceil(1 << s.ctb), p.h.div_ceil(1 << s.ctb));
        if p.partition.is_some() && p.ctb != s.ctb {
            return None;
        }
        let whole = Partition {
            cols: vec![cols],
            rows: vec![rows],
            rectangles: true,
            single: true,
            slices: vec![],
        };
        let t = p.partition.as_ref().unwrap_or(&whole);
        let mut l = Self::grid(t, cols, rows)?;
        if t.rectangles && t.single {
            for sub in &s.subpictures {
                let list = l.single(sub, s.subpictures.len() == 1)?;
                l.slices.push(list)
            }
        } else if t.rectangles {
            l.rectangles(t)?;
        }
        l.index(s)?;
        Some(l)
    }
    fn grid(t: &Partition, cols: usize, rows: usize) -> Option<Self> {
        let col_edges = edges(&spread(cols, &t.cols)?);
        let row_edges = edges(&spread(rows, &t.rows)?);
        let starts = |list: &[usize], n: usize| -> Vec<usize> {
            (0..=n)
                .map(|i| *list.iter().rfind(|&&v| v <= i).unwrap_or(&0))
                .collect()
        };
        let l = Self {
            cols,
            rows,
            left: starts(&col_edges, cols),
            top: starts(&row_edges, rows),
            col_edges,
            row_edges,
            rectangles: t.rectangles,
            ..Default::default()
        };
        Some(l)
    }
    fn append(&self, list: &mut Vec<u32>, x: [usize; 2], y: [usize; 2]) {
        for j in y[0]..y[1] {
            list.extend((x[0]..x[1]).map(|i| (j * self.cols + i) as u32))
        }
    }
    fn single(&self, sub: &Subpicture, whole: bool) -> Option<Vec<u32>> {
        let (cols, rows) = (self.cols, self.rows);
        let (cx, cy) = (&self.col_edges, &self.row_edges);
        let (tiles_x, tiles_y) = (cx.len() - 1, cy.len() - 1);
        let mut list = vec![];
        let [x, y, w, h] = sub.area;
        if whole {
            for j in 0..tiles_y {
                for i in 0..tiles_x {
                    self.append(&mut list, [cx[i], cx[i + 1]], [cy[j], cy[j + 1]])
                }
            }
        } else {
            if x + w > cols || y + h > rows {
                return None;
            }
            let row = cy.iter().rposition(|&v| v <= y)?;
            if y + h <= cy[row + 1] && h < cy[row + 1] - cy[row] {
                // Rows of a single tile.
                self.append(&mut list, [x, x + w], [y, y + h])
            } else {
                self.selected_tiles(&mut list, sub.area)
            }
        }
        Some(list)
    }
    fn selected_tiles(&self, list: &mut Vec<u32>, [x, y, w, h]: [usize; 4]) {
        let (cx, cy) = (&self.col_edges, &self.row_edges);
        let (tiles_x, tiles_y) = (cx.len() - 1, cy.len() - 1);
        for j in (0..tiles_y).filter(|&j| cy[j] >= y && cy[j] < y + h) {
            for i in (0..tiles_x).filter(|&i| cx[i] >= x && cx[i] < x + w) {
                self.append(list, [cx[i], cx[i + 1]], [cy[j], cy[j + 1]])
            }
        }
    }
    fn rectangle_tiles(&self, (x, y): (usize, usize), r: &Rectangle) -> Vec<u32> {
        let (cx, cy) = (&self.col_edges, &self.row_edges);
        let mut list = vec![];
        for j in y..y + r.h {
            for i in x..x + r.w {
                self.append(&mut list, [cx[i], cx[i + 1]], [cy[j], cy[j + 1]])
            }
        }
        list
    }
    fn rectangles(&mut self, t: &Partition) -> Option<()> {
        let (cx, cy) = (&self.col_edges, &self.row_edges);
        let (tiles_x, tiles_y) = (cx.len() - 1, cy.len() - 1);
        for r in &t.slices {
            let (x, y) = (r.tile % tiles_x, r.tile / tiles_x);
            if x + r.w > tiles_x || y + r.h > tiles_y {
                return None;
            }
            if r.heights.is_empty() {
                let list = self.rectangle_tiles((x, y), r);
                self.slices.push(list);
                continue;
            }
            let mut at = cy[y];
            for h in &r.heights {
                let mut list = vec![];
                self.append(&mut list, [cx[x], cx[x + 1]], [at, at + h]);
                at += h;
                self.slices.push(list)
            }
        }
        Some(())
    }
    fn index(&mut self, s: &Sequence) -> Option<()> {
        let (cols, rows) = (self.cols, self.rows);
        // Every tree block belongs to one slice.
        if self.rectangles {
            let mut seen = vec![false; cols * rows];
            for &a in self.slices.iter().flatten() {
                if std::mem::replace(&mut seen[a as usize], true) {
                    return None;
                }
            }
            if self.slices.iter().any(|v| v.is_empty()) {
                return None;
            }
        }
        self.inside = s
            .subpictures
            .iter()
            .map(|sub| {
                let [x, y, w, h] = sub.area;
                let holds = |list: &Vec<u32>| {
                    let (i, j) = (list[0] as usize % cols, list[0] as usize / cols);
                    (x..x + w).contains(&i) && (y..y + h).contains(&j)
                };
                (0..self.slices.len())
                    .filter(|&i| holds(&self.slices[i]))
                    .collect()
            })
            .collect();
        Some(())
    }
    pub fn tiles(&self) -> usize {
        (self.col_edges.len() - 1) * (self.row_edges.len() - 1)
    }
    /// Tree blocks of some tiles in raster order.
    pub fn raster(&self, first: usize, count: usize) -> Option<Vec<u32>> {
        let n = self.col_edges.len() - 1;
        if first.checked_add(count)? > self.tiles() {
            return None;
        }
        let mut list = vec![];
        for t in first..first + count {
            for y in self.row_edges[t / n]..self.row_edges[t / n + 1] {
                for x in self.col_edges[t % n]..self.col_edges[t % n + 1] {
                    list.push((y * self.cols + x) as u32)
                }
            }
        }
        Some(list)
    }
}
