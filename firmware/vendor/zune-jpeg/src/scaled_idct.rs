//! wakey patch: an IDCT to fewer samples than the block's 8 × 8, for
//! `decode_planes`: n × n samples from the block's n × n lowest
//! frequencies. Averaging the 8-point IDCT's basis over a group of r = 8 / n
//! pixels gives cos((2m + 1) kπ / 2n) times D_k, the mean of
//! cos((2j + 1 − r) kπ / 16) over the group (cos(kπ/16) for halves): with
//! these weights a sample is exactly the average of the pixels it covers
//! as far as those frequencies go. The higher ones are left out (a block
//! with nothing coded beyond the n × n corner, most of a photo's, comes
//! out exact): what of them would survive the average is aliasing, which
//! the picture's further shrinking averages away. Measured against the
//! full IDCT and a box filter: photos within one step of RGB565.
//!
//! The weights are symmetric about the middle (even frequencies even, odd
//! ones odd), so each 1-D transform is a butterfly: 6 multiplies for 4
//! samples, 48 per block (in 32-bit integers: constants in 1/4096, two
//! fractional bits between the passes; a valid JPEG's coefficients stay
//! far from overflowing, a broken one gets wrong samples, not a panic). A
//! block with only its DC is a constant.

/// 4 samples from 8, in 1/4096: frequency 0 (all samples), 1 (`P`, `Q`,
/// −`Q`, −`P`), 2 (`S`, −`S`, −`S`, `S`) and 3 (`T`, −`W`, `W`, −`T`).
const C0: i32 = 1448;
const P: i32 = 1856;
const Q: i32 = 769;
const S: i32 = 1338;
const T: i32 = 652;
const W: i32 = 1573;
/// 2 samples from 8: frequency 0 (both), 1 (`U`, −`U`).
const U: i32 = 1312;

/// The block's coefficients (dequantized, natural order; `len`: how many
/// in zig-zag order were coded) as `n` × `n` samples (n: 1, 2 or 4) into
/// `out`, `stride` apart.
pub(crate) fn idct_scaled(block: &[i32; 64], len: u16, n: usize, out: &mut [u8], stride: usize) {
    if len <= 1 || n == 1 {
        // The DC alone (or a block to one sample: its mean is the DC).
        let v = to_u8(block[0].wrapping_mul(512), 12);
        for l in 0..n {
            out[l * stride..l * stride + n].fill(v);
        }
        return;
    }
    if n == 2 {
        idct_2(block, out, stride);
    } else {
        idct_4(block, out, stride);
    }
}

/// One 4-point transform: `f` (frequencies 0–3) to 4 samples, in 1/4096.
#[inline(always)]
fn butterfly_4(f: [i32; 4]) -> [i32; 4] {
    let a = f[0].wrapping_mul(C0);
    let s2 = f[2].wrapping_mul(S);
    let (e0, e1) = (a.wrapping_add(s2), a.wrapping_sub(s2));
    let o0 = f[1].wrapping_mul(P).wrapping_add(f[3].wrapping_mul(T));
    let o1 = f[1].wrapping_mul(Q).wrapping_sub(f[3].wrapping_mul(W));
    [
        e0.wrapping_add(o0),
        e1.wrapping_add(o1),
        e1.wrapping_sub(o1),
        e0.wrapping_sub(o0),
    ]
}

fn idct_4(block: &[i32; 64], out: &mut [u8], stride: usize) {
    // Along each row of frequencies (to 1/4 of the coefficients' unit),
    // then down the columns.
    let mut rows = [[0i32; 4]; 4];
    for (v, row) in rows.iter_mut().enumerate() {
        let f = [block[v * 8], block[v * 8 + 1], block[v * 8 + 2], block[v * 8 + 3]];
        if f == [0; 4] {
            continue;
        }
        *row = butterfly_4(f).map(|x| x.wrapping_add(1 << 9) >> 10);
    }
    let mut cols = [[0i32; 4]; 4];
    for m in 0..4 {
        cols[m] = butterfly_4([rows[0][m], rows[1][m], rows[2][m], rows[3][m]]);
    }
    for l in 0..4 {
        let line = &mut out[l * stride..l * stride + 4];
        for m in 0..4 {
            line[m] = to_u8(cols[m][l], 14);
        }
    }
}

fn idct_2(block: &[i32; 64], out: &mut [u8], stride: usize) {
    let row = |v: usize| {
        let (a, b) = (block[v * 8].wrapping_mul(C0), block[v * 8 + 1].wrapping_mul(U));
        [a.wrapping_add(b), a.wrapping_sub(b)].map(|x| x.wrapping_add(1 << 9) >> 10)
    };
    let (r0, r1) = (row(0), row(1));
    for l in 0..2 {
        let line = &mut out[l * stride..l * stride + 2];
        for m in 0..2 {
            let (a, b) = (r0[m].wrapping_mul(C0), r1[m].wrapping_mul(U));
            let v = if l == 0 { a.wrapping_add(b) } else { a.wrapping_sub(b) };
            line[m] = to_u8(v, 14);
        }
    }
}

/// A level-shifted sample in 1/2^`bits` to 0–255, rounded.
#[inline(always)]
fn to_u8(v: i32, bits: u32) -> u8 {
    (v.wrapping_add((128 << bits) + (1 << (bits - 1))) >> bits).clamp(0, 255) as u8
}
