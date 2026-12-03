//! PDF 행렬 `[a b c d e f]`(행 벡터 관례: p' = p × M).

pub type Matrix = [f32; 6];

pub const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `m1 × m2`(먼저 m1, 그다음 m2를 적용).
pub fn mul(m1: &Matrix, m2: &Matrix) -> Matrix {
    let [a1, b1, c1, d1, e1, f1] = *m1;
    let [a2, b2, c2, d2, e2, f2] = *m2;
    [
        a1 * a2 + b1 * c2,
        a1 * b2 + b1 * d2,
        c1 * a2 + d1 * c2,
        c1 * b2 + d1 * d2,
        e1 * a2 + f1 * c2 + e2,
        e1 * b2 + f1 * d2 + f2,
    ]
}

pub fn invert(m: &Matrix) -> Option<Matrix> {
    let [a, b, c, d, e, f] = *m;
    let det = a * d - b * c;
    if det.abs() < 1e-12 {
        return None;
    }
    let (ia, ib, ic, id) = (d / det, -b / det, -c / det, a / det);
    Some([ia, ib, ic, id, -(e * ia + f * ic), -(e * ib + f * id)])
}

pub fn apply(m: &Matrix, x: f32, y: f32) -> (f32, f32) {
    let [a, b, c, d, e, f] = *m;
    (x * a + y * c + e, x * b + y * d + f)
}

/// 벡터(이동 없이).
pub fn apply_vec(m: &Matrix, x: f32, y: f32) -> (f32, f32) {
    let [a, b, c, d, ..] = *m;
    (x * a + y * c, x * b + y * d)
}

/// x축 방향 배율(글자 크기 계산용).
pub fn scale_x(m: &Matrix) -> f32 {
    m[0].hypot(m[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_and_product() {
        let m: Matrix = [0.0, 2.0, -3.0, 0.0, 10.0, 20.0];
        let i = invert(&m).unwrap();
        let p = mul(&m, &i);
        for (x, y) in p.iter().zip(IDENTITY) {
            assert!((x - y).abs() < 1e-5, "{p:?}");
        }
        assert_eq!(apply(&m, 1.0, 0.0), (10.0, 22.0));
    }
}
