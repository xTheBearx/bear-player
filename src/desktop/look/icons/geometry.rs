//! Logical paths shared by icon painting and stroke coverage tests.
use crate::desktop::look::Icon;
pub(super) type Point = (i32, i32);
pub(super) type Paths = &'static [&'static [Point]];

pub(super) fn paths(icon: Icon) -> Paths {
    use Icon::*;
    match icon {
        Full | Leave => corners(icon),
        Shuffle | Repeat => mode(icon),
        Volume | Muted => speaker(icon),
        Split | Cinema | Compact | Details => layout(icon),
        Menu | Queue | More | Plus => controls(icon),
        Find => &[
            &[(-3, -6), (0, -6), (3, -3), (3, 0), (0, 3), (-3, 3)],
            &[(-3, 3), (-6, 0), (-6, -3), (-3, -6)],
            &[(2, 2), (6, 6)],
        ],
        Cross => &[&[(-4, -4), (4, 4)], &[(-4, 4), (4, -4)]],
        Down => &[&[(-4, -2), (0, 2), (4, -2)]],
        Play | Pause | Previous | Next | Stop => &[],
    }
}

fn layout(icon: Icon) -> Paths {
    const PANEL: &[Point] = &[(-7, -5), (6, -5), (6, 5), (-7, 5), (-7, -5)];
    match icon {
        Icon::Split => &[PANEL, &[(1, -5), (1, 5)]],
        Icon::Compact => &[PANEL, &[(-7, 0), (6, 0)]],
        Icon::Details => &[
            &[(-6, -7), (6, -7), (6, 6), (-6, 6), (-6, -7)],
            &[(0, -4), (0, -4)],
            &[(0, -1), (0, 3)],
        ],
        _ => &[PANEL],
    }
}

fn controls(icon: Icon) -> Paths {
    match icon {
        Icon::Menu => {
            const MID: &[Point] = &[(-7, 0), (6, 0)];
            &[&[(-7, -5), (6, -5)], MID, &[(-7, 5), (6, 5)]]
        }
        Icon::Queue => &[
            &[(-7, -4), (-6, -4)],
            &[(-3, -4), (6, -4)],
            &[(-7, 0), (-6, 0)],
            &[(-3, 0), (6, 0)],
            &[(-7, 4), (-6, 4)],
            &[(-3, 4), (6, 4)],
        ],
        Icon::Plus => &[&[(-6, 0), (6, 0)], &[(0, -6), (0, 6)]],
        _ => &[&[(-5, 0), (-5, 0)], &[(0, 0), (0, 0)], &[(5, 0), (5, 0)]],
    }
}

fn mode(icon: Icon) -> Paths {
    if icon == Icon::Shuffle {
        &[
            &[(-7, -4), (-4, -4), (3, 4), (6, 4)],
            &[(-7, 4), (-4, 4), (3, -4), (6, -4)],
            &[(4, 2), (6, 4), (4, 6)],
            &[(4, -2), (6, -4), (4, -6)],
        ]
    } else {
        &[
            &[(-7, -4), (6, -4)],
            &[(4, -6), (6, -4), (4, -2)],
            &[(6, 4), (-7, 4)],
            &[(-5, 6), (-7, 4), (-5, 2)],
        ]
    }
}

fn speaker(icon: Icon) -> Paths {
    const HORN: &[Point] = &[
        (-7, -2),
        (-4, -2),
        (0, -6),
        (0, 6),
        (-4, 2),
        (-7, 2),
        (-7, -2),
    ];
    if icon == Icon::Muted {
        &[HORN, &[(2, -2), (6, 2)], &[(2, 2), (6, -2)]]
    } else {
        &[HORN, &[(2, -2), (3, 0), (2, 2)], &[(5, -4), (6, 0), (5, 4)]]
    }
}

fn corners(icon: Icon) -> Paths {
    if icon == Icon::Full {
        &[
            &[(-7, -2), (-7, -6), (-3, -6)],
            &[(6, -2), (6, -6), (2, -6)],
            &[(-7, 2), (-7, 6), (-3, 6)],
            &[(6, 2), (6, 6), (2, 6)],
        ]
    } else {
        &[
            &[(-7, -2), (-3, -2), (-3, -6)],
            &[(6, -2), (2, -2), (2, -6)],
            &[(-7, 2), (-3, 2), (-3, 6)],
            &[(6, 2), (2, 2), (2, 6)],
        ]
    }
}
