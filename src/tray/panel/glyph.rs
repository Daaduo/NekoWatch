use super::*;
#[derive(Clone, Copy)]
pub(super) enum Symbol {
    Pin,
    Close,
    Check,
    Arrow,
    Back,
    Bolt,
    Lock,
    Unlock,
    Pause,
    Play,
    Panel,
    History,
    More,
    Chart,
    Sliders,
    Folder,
    Power,
    Gear,
    File,
}
pub(super) fn icon(c: &Canvas, x: f32, y: f32, g: Symbol, ink: u32) {
    use Symbol::*;
    let point = |a: i8, b: i8| (x + a as f32, y + b as f32);
    let stroke = |points: &[(i8, i8)]| {
        for pair in points.windows(2) {
            let [(a, b), (u, v)] = [pair[0], pair[1]];
            c.line(point(a, b), point(u, v), 1.6, ink);
        }
        for &(a, b) in points {
            let (u, v) = point(a, b);
            c.circle(u, v, 0.8, ink);
        }
    };
    let frame =
        |dx: f32, dy: f32, w: f32, h: f32, r: f32| c.outline([x + dx, y + dy, w, h], r, 1.5, ink);
    match g {
        Pin => {
            stroke(&[
                (-4, -7),
                (4, -7),
                (3, -6),
                (3, -2),
                (6, 1),
                (-6, 1),
                (-3, -2),
                (-3, -6),
                (-4, -7),
            ]);
            stroke(&[(0, 1), (0, 7)]);
        }
        Close => {
            stroke(&[(-5, -5), (5, 5)]);
            stroke(&[(-5, 5), (5, -5)]);
        }
        Check => stroke(&[(-5, 0), (-2, 3), (5, -4)]),
        Arrow => stroke(&[(-2, -4), (2, 0), (-2, 4)]),
        Back => stroke(&[(2, -5), (-3, 0), (2, 5)]),
        Bolt => stroke(&[(1, -8), (-6, 1), (0, 1), (-1, 8), (6, -1), (0, -1), (1, -8)]),
        Lock | Unlock => {
            frame(-6., -1., 12., 8., 2.);
            stroke(&[(-4, -1), (-4, -5), (-2, -7), (2, -7), (4, -5)]);
            if matches!(g, Lock) {
                stroke(&[(4, -5), (4, -1)]);
            }
            c.circle(x, y + 3., 1.25, ink);
        }
        Pause => {
            c.fill([x - 5., y - 6., 3., 12.], 1., ink);
            c.fill([x + 2., y - 6., 3., 12.], 1., ink);
        }
        Play => stroke(&[(-4, -6), (5, 0), (-4, 6), (-4, -6)]),
        Panel => {
            frame(-8., -6., 16., 12., 2.);
            stroke(&[(-3, -5), (-3, 5)]);
        }
        History => {
            stroke(&[(-7, -3), (6, -3), (3, -6)]);
            stroke(&[(7, 3), (-6, 3), (-3, 6)]);
        }
        More => {
            for dx in [-6., 0., 6.] {
                c.circle(x + dx, y, 1.6, ink);
            }
        }
        Chart => {
            stroke(&[(-7, -7), (-7, 6), (7, 6)]);
            stroke(&[(-4, 1), (0, -3), (3, -1), (7, -6)]);
        }
        Sliders => {
            for (dy, dx) in [(-4, -2), (0, 4), (4, -4)] {
                stroke(&[(-7, dy), (7, dy)]);
                c.circle(x + dx as f32, y + dy as f32, 2.2, ink);
            }
        }
        Folder => stroke(&[
            (-8, -5),
            (-2, -5),
            (0, -3),
            (8, -3),
            (8, 6),
            (-8, 6),
            (-8, -5),
        ]),
        Power => {
            stroke(&[(0, -7), (0, 0)]);
            stroke(&[
                (-4, -5),
                (-7, -1),
                (-6, 4),
                (-3, 7),
                (3, 7),
                (6, 4),
                (7, -1),
                (4, -5),
            ]);
        }
        Gear => {
            frame(-6., -6., 12., 12., 6.);
            frame(-2., -2., 4., 4., 2.);
            for i in 0..8 {
                let (a, b) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                c.line((x + 6. * a, y + 6. * b), (x + 8. * a, y + 8. * b), 2.2, ink);
            }
        }
        File => {
            frame(-6., -7., 12., 14., 1.5);
            stroke(&[(-3, -2), (3, -2)]);
            stroke(&[(-3, 2), (2, 2)]);
        }
    }
}
