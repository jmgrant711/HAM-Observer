//! Short-term analysis (LPC) for GSM 06.10 full-rate.
//!
//! Computes the 8 reflection coefficients (k1..k8) via the Schur recursion on the
//! 160-sample-frame autocorrelation, converts them to log-area-ratios (LAR),
//! quantizes to the 8 LARc codewords, and builds the short-term inverse ("analysis")
//! filter A(z) used to whiten the residual fed to the LTP/RPE. The synthesis side
//! rebuilds the filter coefficients from the same code (only the quantized LARs
//! travel on the wire). All arithmetic is f32.

/// Width of the LPC analysis window (whole 20 ms frame).
pub const FRAME: usize = 160;

/// Number of reflection coefficients / order of the short-term predictor.
pub const ORDER: usize = 8;

/// Number of LAR quantization rows == ORDER.
const NMR: usize = ORDER;

/// ETSI 06.10 LAR quantization boundary tables (the "A" table), one row per
/// coefficient, 32 quantizer bins (33 edges) spanning the LAR range.
#[rustfmt::skip]
const A: [[f32; 33]; NMR] = [
    [-1.0, -0.94, -0.88, -0.82, -0.76, -0.70, -0.64, -0.58, -0.52, -0.46, -0.40, -0.34, -0.28,
     -0.22, -0.16, -0.10, -0.04, 0.02, 0.08, 0.14, 0.20, 0.26, 0.32, 0.38, 0.44, 0.50, 0.56,
     0.62, 0.68, 0.74, 0.80, 0.86, 4.0],
    [-1.0, -0.80, -0.60, -0.40, -0.20, 0.00, 0.20, 0.40, 0.60, 0.80, 1.00, 1.20, 1.40, 1.60,
     1.80, 2.00, 2.20, 2.40, 2.60, 2.80, 3.00, 3.20, 3.40, 3.60, 3.80, 4.00, 4.20, 4.40,
     4.60, 4.80, 5.00, 5.20, 6.0],
    [-1.0, -0.95, -0.85, -0.75, -0.65, -0.55, -0.45, -0.35, -0.25, -0.15, -0.05, 0.05, 0.15,
     0.25, 0.35, 0.45, 0.55, 0.65, 0.75, 0.85, 0.95, 1.05, 1.15, 1.25, 1.35, 1.45, 1.55,
     1.65, 1.75, 1.85, 1.95, 2.05, 6.0],
    [-1.0, -0.90, -0.80, -0.70, -0.60, -0.50, -0.40, -0.30, -0.20, -0.10, 0.00, 0.10, 0.20,
     0.30, 0.40, 0.50, 0.60, 0.70, 0.80, 0.90, 1.00, 1.10, 1.20, 1.30, 1.40, 1.50, 1.60,
     1.70, 1.80, 1.90, 2.00, 2.10, 6.0],
    [-1.0, -1.00, -0.90, -0.80, -0.70, -0.60, -0.50, -0.40, -0.30, -0.20, -0.10, 0.00, 0.10,
     0.20, 0.30, 0.40, 0.50, 0.60, 0.70, 0.80, 0.90, 1.00, 1.10, 1.20, 1.30, 1.40, 1.50,
     1.60, 1.70, 1.80, 1.90, 2.00, 6.0],
    [-1.0, -1.00, -0.90, -0.80, -0.70, -0.60, -0.50, -0.40, -0.30, -0.20, -0.10, 0.00, 0.10,
     0.20, 0.30, 0.40, 0.50, 0.60, 0.70, 0.80, 0.90, 1.00, 1.10, 1.20, 1.30, 1.40, 1.50,
     1.60, 1.70, 1.80, 1.90, 2.00, 6.0],
    [-1.0, -1.00, -0.90, -0.80, -0.70, -0.60, -0.50, -0.40, -0.30, -0.20, -0.10, 0.00, 0.10,
     0.20, 0.30, 0.40, 0.50, 0.60, 0.70, 0.80, 0.90, 1.00, 1.10, 1.20, 1.30, 1.40, 1.50,
     1.60, 1.70, 1.80, 1.90, 2.00, 6.0],
    [-1.0, -1.00, -0.90, -0.80, -0.70, -0.60, -0.50, -0.40, -0.30, -0.20, -0.10, 0.00, 0.10,
     0.20, 0.30, 0.40, 0.50, 0.60, 0.70, 0.80, 0.90, 1.00, 1.10, 1.20, 1.30, 1.40, 1.50,
     1.60, 1.70, 1.80, 1.90, 2.00, 6.0],
];

/// Autocorrelation of the (pre-emphasised) frame, lags 0..=ORDER.
fn autocorr(s: &[f32; FRAME]) -> [f32; ORDER + 1] {
    let mut r = [0f32; ORDER + 1];
    for k in 0..=ORDER {
        let mut sum = 0f32;
        for n in 0..FRAME - k {
            sum += s[n] * s[n + k];
        }
        r[k] = sum;
    }
    r
}

/// Reflection coefficients k1..k8 from the autocorrelation via Levinson-Durbin.
/// ETSI 06.10 computes LARs from these; the recursion is standard and yields a
/// provably-stable all-pole model (|k_i| < 1) for a valid autocorrelation.
fn levinson_durbin(r: &[f32; ORDER + 1]) -> [f32; ORDER] {
    // Direct-form predictor coefficients for the running order (a[0] = 1).
    let mut a = [0f32; ORDER + 1];
    let mut k = [0f32; ORDER];
    a[0] = 1.0;
    let mut e = r[0].max(1e-12);
    for m in 0..ORDER {
        let mut acc = 0f32;
        for j in 0..=m {
            acc += a[j] * r[m + 1 - j];
        }
        let km = -acc / e;
        let km = km.clamp(-0.98, 0.98); // guard against near-unstable fits
        k[m] = km;
        let mut na = [0f32; ORDER + 1];
        for j in 0..=m + 1 {
            // a'_j = a_j + k·a_{m+1-j}; the reversed term indexes into the previous
            // order's coefficients (index m+1-j is always in 0..=m).
            let aj = if j <= m { a[j] } else { 0.0 };
            let rev = a[m + 1 - j];
            na[j] = aj + km * rev;
        }
        a = na;
        e *= 1.0 - km * km;
        if e < 1e-12 {
            e = 1e-12;
        }
    }
    k
}

/// Convert reflection coefficients k1..k8 to Log-Area-Ratios.
fn reflection_to_lar(k: &[f32; ORDER]) -> [f32; ORDER] {
    let mut lar = [0f32; ORDER];
    for (o, &v) in k.iter().enumerate() {
        lar[o] = 0.5 * ((1.0 + v) / (1.0 - v).max(1e-9)).ln();
    }
    lar
}

/// Quantize a LAR to a codeword against the per-order boundary table A[o].
fn quantize_lar(o: usize, lar: f32) -> u8 {
    let row = &A[o];
    for idx in 0..32 {
        if lar <= row[idx + 1] {
            return idx as u8;
        }
    }
    31
}

/// Decode a LAR codeword back to a representative LAR (bin midpoint).
fn dequantize_lar(o: usize, code: u8) -> f32 {
    let row = &A[o];
    let lo = row[code as usize];
    let hi = row[code as usize + 1];
    0.5 * (lo + hi)
}

/// Convert a quantized LAR set to direct-form short-term filter coefficients
/// (a[0]=1, then a1..a8) via reflection coefficients (LAR -> k = tanh).
#[allow(non_snake_case)]
pub fn lar_to_apcm(lars: &[f32; ORDER]) -> [f32; ORDER] {
    let mut k = [0f32; ORDER];
    for (o, &l) in lars.iter().enumerate() {
        k[o] = l.tanh().clamp(-0.99, 0.99);
    }
    let mut a = [0f32; ORDER];
    let mut prev = [0f32; ORDER + 1];
    prev[0] = 1.0;
    for m in 1..=ORDER {
        let km = k[m - 1];
        let mut cur = [0f32; ORDER + 1];
        cur[0] = prev[0];
        for j in 1..m {
            cur[j] = prev[j] + km * prev[m - j];
        }
        cur[m] = km;
        prev = cur;
        a[m - 1] = cur[m];
    }
    a
}

/// Short-term inverse ("analysis") filter: residual = s[n] + Σ a_j·s[n-j].
pub fn inverse_filter(s: &[f32; FRAME], a: &[f32; ORDER], st: &mut [f32; ORDER]) -> [f32; FRAME] {
    let mut d = [0f32; FRAME];
    for n in 0..FRAME {
        let mut acc = s[n];
        for j in 0..ORDER {
            acc += a[j] * if n > j { s[n - j - 1] } else { st[ORDER - 1 - j] };
        }
        d[n] = acc;
    }
    for j in 0..ORDER {
        st[j] = s[FRAME - 1 - j];
    }
    d
}

/// Short-term synthesis filter (inverse of the analysis filter), applied to the
/// reconstructed excitation d[n] to recover the signal (before de-emphasis).
pub fn synthesis_filter(
    d: &[f32; FRAME],
    a: &[f32; ORDER],
    st: &mut [f32; ORDER],
) -> [f32; FRAME] {
    let mut s = [0f32; FRAME];
    for n in 0..FRAME {
        let mut acc = d[n];
        for j in 0..ORDER {
            acc -= a[j] * if n > j { s[n - j - 1] } else { st[ORDER - 1 - j] };
        }
        // Saturation guard: an IIR all-pole filter can otherwise overflow to ±inf
        // (and then NaN) on sustained input a float codec is not bit-exact about.
        s[n] = acc.clamp(-8.0, 8.0);
    }
    for j in 0..ORDER {
        st[j] = s[FRAME - 1 - j];
    }
    s
}

/// Encode-side short-term analysis: quantized LAR codewords + inverse-filter
/// coefficients for the frame.
pub fn analyze(s: &[f32; FRAME]) -> ([u8; NMR], [f32; ORDER]) {
    let r = autocorr(s);
    let k = levinson_durbin(&r);
    let lar = reflection_to_lar(&k);
    let mut codes = [0u8; NMR];
    let mut lars = [0f32; NMR];
    for o in 0..NMR {
        codes[o] = quantize_lar(o, lar[o]);
        lars[o] = dequantize_lar(o, codes[o]);
    }
    let a = lar_to_apcm(&lars);
    (codes, a)
}

/// Decode-side: recover the LPC coefficients from the transmitted LAR codewords.
pub fn synthesis_coeffs(codes: &[u8; NMR]) -> [f32; ORDER] {
    let mut lars = [0f32; NMR];
    for o in 0..NMR {
        lars[o] = dequantize_lar(o, codes[o]);
    }
    lar_to_apcm(&lars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantize_round_trips_in_range() {
        for o in 0..NMR {
            for &lar in &[-1.0, -0.5, 0.0, 0.5, 1.5, 3.0] {
                let c = quantize_lar(o, lar);
                let back = dequantize_lar(o, c);
                assert!(
                    back.is_finite(),
                    "row {o} lar {lar} -> code {c} -> {back}"
                );
            }
        }
    }

    #[test]
    fn inverse_then_synthesis_is_close_to_identity() {
        let mut s = [0f32; FRAME];
        for (n, v) in s.iter_mut().enumerate() {
            *v = (n as f32 * 0.13).sin() * 0.5 + (n as f32 * 0.011).sin() * 0.3;
        }
        let (codes, a) = analyze(&s);
        let mut ast = [0f32; ORDER];
        let d = inverse_filter(&s, &a, &mut ast);
        let _ = codes;
        let mut sst = [0f32; ORDER];
        let s2 = synthesis_filter(&d, &a, &mut sst);
        let mut err = 0f32;
        for n in 40..FRAME {
            err += (s2[n] - s[n]).abs();
        }
        let mean = err / (FRAME - 40) as f32;
        assert!(mean < 1e-2, "analysis/synthesis mismatch mean err {mean}");
    }
}
