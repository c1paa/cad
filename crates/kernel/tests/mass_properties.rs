//! Mass properties use the B-Rep, independently checked against analytic and signed mesh volumes.
use glam::DVec3;
use tenon_kernel::{BoolOp, Curve, Frame, Shape, Xf};

fn trimmed_spline_loft() -> Shape {
    let sections = [11., 15., 12., 16., 13., 16., 12., 15.].into_iter()
        .zip([0., 2., 3.8, 5.1, 7., 9., 10.5, 12.4])
        .enumerate()
        .map(|(i, (radius, z))| {
            let t = i as f64;
            let f = Frame { o: DVec3::new(4.0 * (t * 0.7).sin(), 5.0 * (t * 0.6).sin(), z), ..Frame::XY };
            let c = Curve::Ellipse { c: [0., 0.], rx: radius, ry: radius * (0.72 + 0.1 * t.sin()), rot: 0. };
            Shape::regions(&f, &[("ellipse".into(), c)]).unwrap().0
        })
        .collect::<Vec<_>>();
    let loft = Shape::loft(&sections, false, false, "loft").unwrap();
    let f = Frame { o: DVec3::new(1.0, -1.0, -1.0), ..Frame::XY };
    let bore = Shape::cylinder(&f, 6.52, 6.52, 14.4, "round_tool").unwrap();
    let cut = Shape::boolean(BoolOp::Cut, &[loft], &[bore], false).unwrap();
    assert_eq!(cut.solid_count(), 1);
    let cut = cut.solids().unwrap().remove(0);
    assert_eq!(cut.check(), None, "{}", cut.mass_props().volume);
    cut
}

fn mesh_mass(s: &Shape) -> (f64, DVec3) {
    let mesh = s.mesh(0.005, 0.05).unwrap();
    let points = |i: u32| DVec3::from_array(mesh.pos[i as usize].map(f64::from));
    let (mut volume, mut moment) = (0., DVec3::ZERO);
    for f in mesh.idx.chunks_exact(3) {
        let [a, b, c] = [points(f[0]), points(f[1]), points(f[2])];
        let v = a.dot(b.cross(c)) / 6.;
        volume += v;
        moment += (a + b + c) * (v / 4.);
    }
    (volume, moment / volume)
}

#[test]
fn trimmed_spline_mass_matches_independent_mesh_integration() {
    tenon_kernel::init();
    let cut = trimmed_spline_loft();
    let exact = cut.mass_props();
    let (vol, com) = mesh_mass(&cut);
    assert!(vol > 1., "closed and correctly oriented mesh: {vol}");
    // Mesh is only a comparison, never the source of the production mass properties.
    assert!((exact.volume / vol - 1.).abs() < 0.001, "B-Rep {}, signed mesh {vol}", exact.volume);
    assert!((exact.com - com).length() < 0.03, "B-Rep {}, signed mesh {com}", exact.com);
    assert!(exact.inertia[0] > 0. && exact.inertia[4] > 0. && exact.inertia[8] > 0.);
}

#[test]
fn volume_and_centre_compose_across_distant_solid_copies() {
    tenon_kernel::init();
    let cut = trimmed_spline_loft();
    let p = cut.mass_props();
    let shift = DVec3::new(10_000., -20_000., 13_000.);
    let second = cut.transform(&Xf::translate(shift)).unwrap();
    let flat = Shape::plane_face(&Frame::XY.offset(9.), 16.).unwrap();
    let together = Shape::compound(&[cut, second, flat]).unwrap();
    assert_eq!(together.solid_count(), 2);
    let sum = together.mass_props();
    assert!((sum.volume - 2. * p.volume).abs() < 0.0002, "one {}, compound {}", p.volume, sum.volume);
    assert!((sum.com - p.com - shift * 0.5).length() < 0.0002, "one {}, compound {}", p.com, sum.com);
}

#[test]
fn analytic_cylinder_keeps_known_mass_properties() {
    tenon_kernel::init();
    let cylinder = Shape::cylinder(&Frame::XY, 10., 10., 24., "cylinder").unwrap();
    let p = cylinder.mass_props();
    let volume = std::f64::consts::PI * 100. * 24.;
    assert!((p.volume - volume).abs() < 1e-8, "{}", p.volume);
    assert!((p.com - DVec3::Z * 12.).length() < 1e-8, "{}", p.com);
    assert!((p.inertia[8] - 50. * volume).abs() < 1e-6, "{}", p.inertia[8]);
}
