//! `dxrust`から再公開する数学の型の試験。計算の試験は`dxrust-core`にある。

#![cfg(windows)]

use dxrust::{
    Double4,
    Float2,
    Float4,
    Matrix,
    MatrixD,
    Quaternion,
    QuaternionD,
    Vector,
    VectorD,
    math::RotationOrder,
};

#[test]
fn 原典の型に対応する別名を使える() {
    let position = Vector::new(1.0, 2.0, 3.0);
    let moved = position.transform(&Matrix::translation(Vector::new(10.0, 20.0, 30.0)));
    assert_eq!(moved, Vector::new(11.0, 22.0, 33.0));
    assert_eq!(VectorD::from(moved), VectorD::new(11.0, 22.0, 33.0));
    assert_eq!(
        MatrixD::rotation_euler(RotationOrder::Xyz, 0.0, 0.0, 0.0),
        MatrixD::IDENTITY
    );
    assert_eq!(Float2::new(1.0, 2.0) * 2.0, Float2::new(2.0, 4.0));
    assert_eq!(Double4::from(Float4::new(1.0, 2.0, 3.0, 4.0)).w, 4.0);
    let conjugate = Quaternion::new(1.0, 2.0, 3.0, 4.0).conjugate();
    assert_eq!(
        QuaternionD::from(conjugate),
        QuaternionD::new(-1.0, -2.0, -3.0, 4.0)
    );
}
