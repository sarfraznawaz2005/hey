// 4-bit weights on AVX2: 16 weight rows are interleaved (4 bytes of each of 8 rows per vector), one activation dword is
// broadcast against them. 15 * 127 * 2 * 8 steps = 30480 fits int16, so the sub-block scale is applied once per
// 8 steps, not after each one. Same integers as the row-by-row kernel.
#pragma once
#include <immintrin.h>
#include <stdint.h>
#include <string.h>

static inline void hey_t8(const __m256i * r, __m256i * o) {
    const __m256i a0 = _mm256_unpacklo_epi32(r[0], r[1]), a1 = _mm256_unpackhi_epi32(r[0], r[1]);
    const __m256i a2 = _mm256_unpacklo_epi32(r[2], r[3]), a3 = _mm256_unpackhi_epi32(r[2], r[3]);
    const __m256i a4 = _mm256_unpacklo_epi32(r[4], r[5]), a5 = _mm256_unpackhi_epi32(r[4], r[5]);
    const __m256i a6 = _mm256_unpacklo_epi32(r[6], r[7]), a7 = _mm256_unpackhi_epi32(r[6], r[7]);
    const __m256i b0 = _mm256_unpacklo_epi64(a0, a2), b1 = _mm256_unpackhi_epi64(a0, a2);
    const __m256i b2 = _mm256_unpacklo_epi64(a1, a3), b3 = _mm256_unpackhi_epi64(a1, a3);
    const __m256i b4 = _mm256_unpacklo_epi64(a4, a6), b5 = _mm256_unpackhi_epi64(a4, a6);
    const __m256i b6 = _mm256_unpacklo_epi64(a5, a7), b7 = _mm256_unpackhi_epi64(a5, a7);
    o[0] = _mm256_permute2x128_si256(b0, b4, 0x20); o[1] = _mm256_permute2x128_si256(b1, b5, 0x20);
    o[2] = _mm256_permute2x128_si256(b2, b6, 0x20); o[3] = _mm256_permute2x128_si256(b3, b7, 0x20);
    o[4] = _mm256_permute2x128_si256(b0, b4, 0x31); o[5] = _mm256_permute2x128_si256(b1, b5, 0x31);
    o[6] = _mm256_permute2x128_si256(b2, b6, 0x31); o[7] = _mm256_permute2x128_si256(b3, b7, 0x31);
}

// rows of 256 codes at stride num_k*256 -> per slab 4 KB: [32 dword steps][2 row halves][32 bytes]. In place, 16 rows.
static inline void hey_q4_interleave(uint8_t * q, int n_rows, int num_k) {
    alignas(64) static thread_local uint8_t tmp[16 * 256 * 16];
    const int st = num_k * 256;
    for (int i0 = 0; i0 < n_rows; i0 += 16) {
        uint8_t * base = q + i0 * st;
        const int n = n_rows - i0 < 16 ? n_rows - i0 : 16;
        if (n < 16) memset(base + n * st, 0, (16 - n) * st);
        for (int sl = 0; sl < num_k; sl++) {
            uint8_t * out = tmp + sl * 4096;
            for (int h = 0; h < 2; h++) {
                for (int c = 0; c < 256; c += 32) {
                    __m256i r[8], o[8];
                    for (int i = 0; i < 8; i++) r[i] = _mm256_loadu_si256((const __m256i *) (base + (h * 8 + i) * st + sl * 256 + c));
                    hey_t8(r, o);
                    for (int p = 0; p < 8; p++) _mm256_store_si256((__m256i *) (out + ((c / 4 + p) * 2 + h) * 32), o[p]);
                }
            }
        }
        memcpy(base, tmp, 16 * st);
    }
}

// buf[i * stride + j] += sum, for 16 weight rows i and 16 activation rows j.
// w: one interleaved slab. scales, mins: 16 rows x 8 at row stride nb_stride. d, dmin: 16. q1: activation row j at q1 + j * st1.
// bs: per-16 sums [s][j] at stride bs_stride. d1: 16.
static inline void hey_q4_16x16(const uint8_t * w, const int32_t * scales, const int32_t * mins, int nb_stride,
                                const float * d, const float * dmin, const int8_t * q1, int st1,
                                const int32_t * bs, int bs_stride, const float * d1, float * buf, int stride) {
    alignas(32) int32_t sc[8][2][8], mn[4][2][8];
    for (int i = 0; i < 16; i++) {
        for (int s = 0; s < 8; s++) sc[s][i / 8][i % 8] = scales[i * nb_stride + s] * 0x10001;
        for (int s = 0; s < 4; s++) mn[s][i / 8][i % 8] = mins[i * nb_stride + 2 * s] | (mins[i * nb_stride + 2 * s + 1] << 16);
    }
    alignas(32) float res[16][2][8]; // [j][half][row]
    for (int j = 0; j < 16; j += 4) {
        const int8_t * a[4] = { q1 + j * st1, q1 + (j + 1) * st1, q1 + (j + 2) * st1, q1 + (j + 3) * st1 };
        __m256i acc[4][2];
        for (int t = 0; t < 4; t++) acc[t][0] = acc[t][1] = _mm256_setzero_si256();
        for (int s = 0; s < 8; s++) {
            __m256i x00 = _mm256_setzero_si256(), x01 = x00, x10 = x00, x11 = x00, x20 = x00, x21 = x00, x30 = x00, x31 = x00;
            const __m256i * wp = (const __m256i *) (w + s * 512);
            #pragma GCC unroll 8
            for (int p = 0; p < 8; p++) {
                const __m256i w0 = _mm256_load_si256(wp + 2 * p), w1 = _mm256_load_si256(wp + 2 * p + 1);
                const int o = s * 32 + p * 4;
                __m256i v;
                v = _mm256_castps_si256(_mm256_broadcast_ss((const float *) (a[0] + o)));
                x00 = _mm256_add_epi16(x00, _mm256_maddubs_epi16(w0, v)); x01 = _mm256_add_epi16(x01, _mm256_maddubs_epi16(w1, v));
                v = _mm256_castps_si256(_mm256_broadcast_ss((const float *) (a[1] + o)));
                x10 = _mm256_add_epi16(x10, _mm256_maddubs_epi16(w0, v)); x11 = _mm256_add_epi16(x11, _mm256_maddubs_epi16(w1, v));
                v = _mm256_castps_si256(_mm256_broadcast_ss((const float *) (a[2] + o)));
                x20 = _mm256_add_epi16(x20, _mm256_maddubs_epi16(w0, v)); x21 = _mm256_add_epi16(x21, _mm256_maddubs_epi16(w1, v));
                v = _mm256_castps_si256(_mm256_broadcast_ss((const float *) (a[3] + o)));
                x30 = _mm256_add_epi16(x30, _mm256_maddubs_epi16(w0, v)); x31 = _mm256_add_epi16(x31, _mm256_maddubs_epi16(w1, v));
                // keep the order of the sums: gcc otherwise collects all products first and spills them to the stack
                __asm__("" : "+x"(x00), "+x"(x01), "+x"(x10), "+x"(x11), "+x"(x20), "+x"(x21), "+x"(x30), "+x"(x31));
            }
            const __m256i s0 = _mm256_load_si256((const __m256i *) sc[s][0]), s1 = _mm256_load_si256((const __m256i *) sc[s][1]);
            acc[0][0] = _mm256_add_epi32(acc[0][0], _mm256_madd_epi16(x00, s0)); acc[0][1] = _mm256_add_epi32(acc[0][1], _mm256_madd_epi16(x01, s1));
            acc[1][0] = _mm256_add_epi32(acc[1][0], _mm256_madd_epi16(x10, s0)); acc[1][1] = _mm256_add_epi32(acc[1][1], _mm256_madd_epi16(x11, s1));
            acc[2][0] = _mm256_add_epi32(acc[2][0], _mm256_madd_epi16(x20, s0)); acc[2][1] = _mm256_add_epi32(acc[2][1], _mm256_madd_epi16(x21, s1));
            acc[3][0] = _mm256_add_epi32(acc[3][0], _mm256_madd_epi16(x30, s0)); acc[3][1] = _mm256_add_epi32(acc[3][1], _mm256_madd_epi16(x31, s1));
        }
        for (int t = 0; t < 4; t++) {
            __m256i m0 = _mm256_setzero_si256(), m1 = m0;
            for (int s = 0; s < 4; s++) {
                const int32_t * b = bs + j + t;
                const int lo = b[(4 * s) * bs_stride] + b[(4 * s + 1) * bs_stride], hi = b[(4 * s + 2) * bs_stride] + b[(4 * s + 3) * bs_stride];
                const __m256i v = _mm256_set1_epi32((lo & 0xffff) | (int32_t) ((uint32_t) hi << 16));
                m0 = _mm256_add_epi32(m0, _mm256_madd_epi16(v, _mm256_load_si256((const __m256i *) mn[s][0])));
                m1 = _mm256_add_epi32(m1, _mm256_madd_epi16(v, _mm256_load_si256((const __m256i *) mn[s][1])));
            }
            const __m256 da = _mm256_set1_ps(d1[j + t]);
            for (int h = 0; h < 2; h++) {
                __m256 r = _mm256_mul_ps(_mm256_loadu_ps(d + 8 * h), _mm256_cvtepi32_ps(acc[t][h]));
                r = _mm256_fnmadd_ps(_mm256_loadu_ps(dmin + 8 * h), _mm256_cvtepi32_ps(h ? m1 : m0), r);
                _mm256_store_ps(res[j + t][h], _mm256_mul_ps(r, da));
            }
        }
    }
    for (int h = 0; h < 2; h++) {
        for (int j = 0; j < 16; j += 8) {
            __m256i r[8], o[8];
            for (int t = 0; t < 8; t++) r[t] = _mm256_load_si256((const __m256i *) res[j + t][h]);
            hey_t8(r, o);
            for (int i = 0; i < 8; i++) {
                float * b = buf + (h * 8 + i) * stride + j;
                _mm256_storeu_ps(b, _mm256_add_ps(_mm256_loadu_ps(b), _mm256_castsi256_ps(o[i])));
            }
        }
    }
}
