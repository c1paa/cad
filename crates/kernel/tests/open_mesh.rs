//! A mesh that does not close stays a face of bare triangles, and every query must cope with it.
use tenon_kernel::Shape;

#[test]
fn an_open_mesh_can_be_asked_about() {
    tenon_kernel::init();
    let pos = vec![[0f32, 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    let idx = vec![0u32, 2, 1, 0, 1, 3];
    let (s, solid) = Shape::from_mesh(&pos, &idx).unwrap();
    assert!(!solid);
    let t = s.topo();
    assert_eq!((t.faces.len(), t.faces[0].kind.as_str()), (1, "mesh"));
    assert!((t.faces[0].area - 1.0).abs() < 1e-9);
    assert_eq!(s.mesh(0.01, 0.1).unwrap().idx.len(), 6);
    // as it is kept in documents
    let b = Shape::from_brep(&s.to_brep().unwrap()).unwrap().with_names("x");
    assert_eq!(b.topo().faces[0].name, "x.f1");
    assert_eq!(b.mesh(0.01, 0.1).unwrap().idx.len(), 6);
    assert!((s.transform(&tenon_kernel::Xf::IDENTITY).unwrap().props().area - 1.0).abs() < 1e-9);
}
