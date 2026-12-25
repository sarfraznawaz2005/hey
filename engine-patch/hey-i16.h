// Matrix multiply for 8-bit-valued weights (iq4_nl, iq4_xs, q8_0) on AVX2. Weights are unpacked on the fly to int16, 16 rows
// interleaved in pairs of columns, so one vpmaddwd does 8 rows. No copy of the model in RAM.
#pragma once
#include <immintrin.h>
#include <stdint.h>
#include <string.h>

#define HEY_ROWS 16

// 8 rows x 32 int8 -> 16 vectors of 8 int16 pairs, written at out + 64 * pair (stride of two vectors: 16 rows)
static inline void hey_pairs8(const __m256i * r, int16_t * out) {
    __m256i a[8], b[8], c[8];
    for (int i = 0; i < 4; i++) { a[2*i] = _mm256_unpacklo_epi16(r[2*i], r[2*i+1]); a[2*i+1] = _mm256_unpackhi_epi16(r[2*i], r[2*i+1]); }
    for (int i = 0; i < 2; i++) {
        b[4*i+0] = _mm256_unpacklo_epi32(a[4*i], a[4*i+2]); b[4*i+1] = _mm256_unpackhi_epi32(a[4*i], a[4*i+2]);
        b[4*i+2] = _mm256_unpacklo_epi32(a[4*i+1], a[4*i+3]); b[4*i+3] = _mm256_unpackhi_epi32(a[4*i+1], a[4*i+3]);
    }
    for (int i = 0; i < 4; i++) { c[2*i] = _mm256_unpacklo_epi64(b[i], b[i+4]); c[2*i+1] = _mm256_unpackhi_epi64(b[i], b[i+4]); }
    for (int i = 0; i < 8; i++) {
        _mm256_store_si256((__m256i *) (out + 32 * i),       _mm256_cvtepi8_epi16(_mm256_castsi256_si128(c[i])));
        _mm256_store_si256((__m256i *) (out + 32 * (i + 8)), _mm256_cvtepi8_epi16(_mm256_extracti128_si256(c[i], 1)));
    }
}

// NA activation rows x 16 weight rows, nb blocks of BLK columns. w: 16 int16 pairs-rows per column pair. a[t]: int16 row.
// d0: 16 floats per block, d1[t]: 1 float per block. acc[t]: 16 floats, added to.
template <int NA, int BLK>
static inline void hey_i16_kernel(const int16_t * w, const float * d0, const int16_t * const * a, const float * const * d1, int nb, float * const * acc) {
    __m256 f[NA][2];
    for (int t = 0; t < NA; t++) { f[t][0] = _mm256_loadu_ps(acc[t]); f[t][1] = _mm256_loadu_ps(acc[t] + 8); }
    for (int b = 0; b < nb; b++) {
        __m256i x0 = _mm256_setzero_si256(), x1 = x0, x2 = x0, x3 = x0, x4 = x0, x5 = x0, x6 = x0, x7 = x0;
        const int32_t * p0 = (const int32_t *) (a[0] + b * BLK), * p1 = NA > 1 ? (const int32_t *) (a[1] + b * BLK) : p0,
                      * p2 = NA > 2 ? (const int32_t *) (a[2] + b * BLK) : p0, * p3 = NA > 3 ? (const int32_t *) (a[3] + b * BLK) : p0;
        #pragma GCC unroll 4
        for (int p = 0; p < BLK / 2; p++) {
            const __m256i w0 = _mm256_load_si256((const __m256i *) w), w1 = _mm256_load_si256((const __m256i *) (w + 16)); w += 32;
            __m256i v = _mm256_set1_epi32(p0[p]);
            x0 = _mm256_add_epi32(x0, _mm256_madd_epi16(w0, v)); x1 = _mm256_add_epi32(x1, _mm256_madd_epi16(w1, v));
            if constexpr (NA > 1) { v = _mm256_set1_epi32(p1[p]); x2 = _mm256_add_epi32(x2, _mm256_madd_epi16(w0, v)); x3 = _mm256_add_epi32(x3, _mm256_madd_epi16(w1, v)); }
            if constexpr (NA > 2) { v = _mm256_set1_epi32(p2[p]); x4 = _mm256_add_epi32(x4, _mm256_madd_epi16(w0, v)); x5 = _mm256_add_epi32(x5, _mm256_madd_epi16(w1, v)); }
            if constexpr (NA > 3) { v = _mm256_set1_epi32(p3[p]); x6 = _mm256_add_epi32(x6, _mm256_madd_epi16(w0, v)); x7 = _mm256_add_epi32(x7, _mm256_madd_epi16(w1, v)); }
            // gcc must not collect the products first: it would spill them to the stack
            __asm__("" : "+x"(x0), "+x"(x1), "+x"(x2), "+x"(x3), "+x"(x4), "+x"(x5), "+x"(x6), "+x"(x7));
        }
        const __m256 s0 = _mm256_load_ps(d0 + 16 * b), s1 = _mm256_load_ps(d0 + 16 * b + 8);
        const __m256i x[8] = { x0, x1, x2, x3, x4, x5, x6, x7 };
        #pragma GCC unroll 4
        for (int t = 0; t < NA; t++) {
            const __m256 d = _mm256_broadcast_ss(d1[t] + b);
            f[t][0] = _mm256_fmadd_ps(_mm256_mul_ps(s0, d), _mm256_cvtepi32_ps(x[2*t]), f[t][0]);
            f[t][1] = _mm256_fmadd_ps(_mm256_mul_ps(s1, d), _mm256_cvtepi32_ps(x[2*t+1]), f[t][1]);
        }
    }
    for (int t = 0; t < NA; t++) { _mm256_storeu_ps(acc[t], f[t][0]); _mm256_storeu_ps(acc[t] + 8, f[t][1]); }
}

template <int BLK>
static inline void hey_i16_run(const int16_t * w, const float * d0, const int16_t * const * a, const float * const * d1, int nb, float * const * acc, int na) {
    switch (na) {
        case 1: hey_i16_kernel<1, BLK>(w, d0, a, d1, nb, acc); break;
        case 2: hey_i16_kernel<2, BLK>(w, d0, a, d1, nb, acc); break;
        case 3: hey_i16_kernel<3, BLK>(w, d0, a, d1, nb, acc); break;
        default: hey_i16_kernel<4, BLK>(w, d0, a, d1, nb, acc);
    }
}
