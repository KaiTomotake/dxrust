//! `dxrust`から再公開する図形の試験。計算の試験は`dxrust-core`にある。

#![cfg(windows)]

use dxrust::{
    Vector,
    VectorD,
    geometry::{
        Capsule,
        Segment,
        Sphere,
        Triangle,
        hit_check_line_triangle,
        hit_check_sphere_capsule,
    },
};

#[test]
fn 図形を作って当たり判定に渡せる() {
    let line = Segment::new(Vector::new(1.0, 5.0, 1.0), Vector::new(1.0, -5.0, 1.0));
    let floor = Triangle::new(
        Vector::new(0.0, 0.0, 0.0),
        Vector::new(4.0, 0.0, 0.0),
        Vector::new(0.0, 0.0, 4.0),
    );
    assert_eq!(
        hit_check_line_triangle(line, floor),
        Some(Vector::new(1.0, 0.0, 1.0))
    );

    let ball = Sphere::new(VectorD::new(0.0, 4.0, 0.0), 1.0);
    let body = Capsule::new(
        VectorD::new(0.0, 0.0, 0.0),
        VectorD::new(0.0, 2.0, 0.0),
        1.0,
    );
    assert!(hit_check_sphere_capsule(ball, body));
}
