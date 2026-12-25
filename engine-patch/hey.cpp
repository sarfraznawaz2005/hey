// Batched matmul for iq4_nl, iq4_xs and q8_0 weights, unpacked on the fly (see hey-i16.h). Entry points: tiled.cpp.
#define GGML_COMMON_DECL_CPP
#include "ggml-common.h"
#include "ggml-backend-impl.h"
#include "ggml-impl.h"
#include "ggml-cpu-impl.h"
#include "ggml-cpu.h"
#include "ggml-threading.h"
#include "traits.h"
#include "tiled.h"
#include "hey.h"
#include "hey-i16.h"
#include <algorithm>

static constexpr int KC = 512;      // columns per pass: 16 KB of int16 weights, fits L1
static constexpr int ACT_ROWS = 128; // activation rows per pass
static constexpr int GROUP = 64;     // weight rows per unit of work

struct hey_ws {
    alignas(64) int16_t a[ACT_ROWS][KC];
    alignas(64) int16_t w[HEY_ROWS * KC];
    alignas(64) float   dw[HEY_ROWS * KC / 32];
    float da[ACT_ROWS][KC / 32];
    alignas(64) float acc[ACT_ROWS][GROUP];
};
static_assert(sizeof(hey_ws) <= HEY_WS_SLOT, "workspace too small");

static inline void widen32(const int8_t * q, int16_t * o) {
    _mm256_store_si256((__m256i *) o, _mm256_cvtepi8_epi16(_mm_loadu_si128((const __m128i *) q)));
    _mm256_store_si256((__m256i *) (o + 16), _mm256_cvtepi8_epi16(_mm_loadu_si128((const __m128i *) (q + 16))));
}

alignas(16) static const int8_t NL[16] = { -127, -104, -83, -65, -49, -35, -22, -10, 1, 13, 25, 38, 53, 69, 89, 113 };

struct act_q8_0 {
    static constexpr int BLK = 32;
    static void unpack(const char * row, int k, int n, int16_t * a, float * d) {
        const block_q8_0 * x = (const block_q8_0 *) row + k / 32;
        for (int b = 0; b < n / 32; b++) { widen32(x[b].qs, a + b * 32); d[b] = _cvtsh_ss(x[b].d); }
    }
};
struct fmt_iq4_nl : act_q8_0 {
    static void unpack8(const char * const * rows, int k, int n, int16_t * w, float * d) {
        const __m256i lut = _mm256_broadcastsi128_si256(_mm_load_si128((const __m128i *) NL)), m = _mm256_set1_epi8(15);
        for (int b = 0; b < n / 32; b++) {
            __m256i r[8]; alignas(16) uint16_t s[8];
            for (int i = 0; i < 8; i++) {
                const block_iq4_nl & x = ((const block_iq4_nl *) rows[i])[k / 32 + b];
                const __m128i q = _mm_loadu_si128((const __m128i *) x.qs);
                s[i] = x.d; r[i] = _mm256_shuffle_epi8(lut, _mm256_and_si256(_mm256_set_m128i(_mm_srli_epi16(q, 4), q), m));
            }
            hey_pairs8(r, w + b * 512); _mm256_store_ps(d + b * 16, _mm256_cvtph_ps(_mm_load_si128((const __m128i *) s)));
        }
    }
};
struct fmt_q8_0 : act_q8_0 {
    static void unpack8(const char * const * rows, int k, int n, int16_t * w, float * d) {
        for (int b = 0; b < n / 32; b++) {
            __m256i r[8]; alignas(16) uint16_t s[8];
            for (int i = 0; i < 8; i++) {
                const block_q8_0 & x = ((const block_q8_0 *) rows[i])[k / 32 + b];
                s[i] = x.d; r[i] = _mm256_loadu_si256((const __m256i *) x.qs);
            }
            hey_pairs8(r, w + b * 512); _mm256_store_ps(d + b * 16, _mm256_cvtph_ps(_mm_load_si128((const __m128i *) s)));
        }
    }
};
struct fmt_iq4_xs {
    static constexpr int BLK = 256;
    static void unpack(const char * row, int k, int n, int16_t * a, float * d) {
        const block_q8_K * x = (const block_q8_K *) row + k / 256;
        for (int b = 0; b < n / 256; b++) { for (int i = 0; i < 256; i += 32) widen32(x[b].qs + i, a + b * 256 + i); d[b] = x[b].d; }
    }
    // the 6-bit sub-block scale goes into the weight: 127 * 32 fits int16
    static void unpack8(const char * const * rows, int k, int n, int16_t * w, float * d) {
        const __m256i lut = _mm256_broadcastsi128_si256(_mm_load_si128((const __m128i *) NL)), m = _mm256_set1_epi8(15);
        for (int b = 0; b < n / 256; b++) {
            for (int i = 0; i < 8; i++) d[b * 16 + i] = _cvtsh_ss(((const block_iq4_xs *) rows[i])[k / 256 + b].d);
            for (int s = 0; s < 8; s++) {
                __m256i r[8]; alignas(32) int32_t sc[8];
                for (int i = 0; i < 8; i++) {
                    const block_iq4_xs & x = ((const block_iq4_xs *) rows[i])[k / 256 + b];
                    const int ls = (((x.scales_l[s / 2] >> 4 * (s % 2)) & 0xf) | (((x.scales_h >> 2 * s) & 3) << 4)) - 32;
                    sc[i] = (int32_t) (((uint32_t) ls & 0xffff) * 0x10001u);
                    const __m128i q = _mm_loadu_si128((const __m128i *) (x.qs + 16 * s));
                    r[i] = _mm256_shuffle_epi8(lut, _mm256_and_si256(_mm256_set_m128i(_mm_srli_epi16(q, 4), q), m));
                }
                int16_t * o = w + (b * 8 + s) * 512;
                hey_pairs8(r, o);
                const __m256i v = _mm256_load_si256((const __m256i *) sc);
                for (int p = 0; p < 16; p++) _mm256_store_si256((__m256i *) (o + 32 * p), _mm256_mullo_epi16(v, _mm256_load_si256((const __m256i *) (o + 32 * p))));
            }
        }
    }
};

// weight rows [r0, r1) (at most GROUP) x na activation rows (at most ACT_ROWS), written to cols[j][r0..r1)
template <typename F>
static void window(const char * w0, size_t nbw, int64_t r0, int64_t r1, int64_t ne00, const char * const * acts, float * const * cols, int na, hey_ws * ws) {
    static const char zero[1 << 16] = {}; // stands in for the missing rows of the last group of 16
    memset(ws->acc, 0, na * sizeof(ws->acc[0]));
    for (int64_t k = 0; k < ne00; k += KC) {
        const int n = (int) std::min<int64_t>(KC, ne00 - k);
        for (int j = 0; j < na; j++) F::unpack(acts[j], (int) k, n, ws->a[j], ws->da[j]);
        for (int64_t r = r0; r < r1; r += HEY_ROWS) {
            const char * rows[HEY_ROWS];
            for (int i = 0; i < HEY_ROWS; i++) rows[i] = r + i < r1 ? w0 + (r + i) * nbw : zero;
            F::unpack8(rows,     (int) k, n, ws->w,      ws->dw);
            F::unpack8(rows + 8, (int) k, n, ws->w + 16, ws->dw + 8);
            for (int j = 0; j < na; j += 4) {
                const int16_t * a[4]; const float * d[4]; float * o[4]; const int nj = std::min(4, na - j);
                for (int t = 0; t < nj; t++) { a[t] = ws->a[j + t]; d[t] = ws->da[j + t]; o[t] = ws->acc[j + t] + (r - r0); }
                hey_i16_run<F::BLK>(ws->w, ws->dw, a, d, n / F::BLK, o, nj);
            }
        }
    }
    for (int j = 0; j < na; j++) memcpy(cols[j] + r0, ws->acc[j], (r1 - r0) * sizeof(float));
}

// One to three activation rows (writing): weight row by weight row, the activations prepared once per call.
struct alignas(32) act_one { int8_t abs[32], q[32]; float d[8]; };
static void window_one_iq4_nl(const char * w0, size_t nbw, int64_t r0, int64_t r1, int64_t ne00, const char * const * acts, float * const * cols, int na, hey_ws * ws) {
    const __m256i lut = _mm256_broadcastsi128_si256(_mm_load_si128((const __m128i *) NL)), m = _mm256_set1_epi8(15);
    const __m256i one = _mm256_set1_epi16(1), sh = _mm256_set_epi64x(4, 4, 0, 0); // low codes to the low half, high codes to the high half
    act_one * a = (act_one *) ws; // 96 bytes per 32 columns: at most 350 KB, see the row limit in pick()
    const int nb = (int) (ne00 / 32);
    for (int j = 0; j < na; j++) {
        for (int b = 0; b < nb; b++) {
            const block_q8_0 & x = ((const block_q8_0 *) acts[j])[b];
            const __m256i q = _mm256_loadu_si256((const __m256i *) x.qs);
            _mm256_store_si256((__m256i *) a[b].q, q); _mm256_store_si256((__m256i *) a[b].abs, _mm256_abs_epi8(q)); _mm256_store_ps(a[b].d, _mm256_set1_ps(_cvtsh_ss(x.d)));
        }
        for (int64_t r = r0; r < r1; r++) {
            const block_iq4_nl * x = (const block_iq4_nl *) (w0 + r * nbw);
            __m256 s0 = _mm256_setzero_ps(), s1 = s0;
            auto add = [&](int b, __m256 s) {
                const __m256i v = _mm256_shuffle_epi8(lut, _mm256_and_si256(_mm256_srlv_epi64(_mm256_broadcastsi128_si256(_mm_loadu_si128((const __m128i *) x[b].qs)), sh), m));
                const __m256i p = _mm256_madd_epi16(_mm256_maddubs_epi16(_mm256_load_si256((const __m256i *) a[b].abs), _mm256_sign_epi8(v, _mm256_load_si256((const __m256i *) a[b].q))), one);
                return _mm256_fmadd_ps(_mm256_mul_ps(_mm256_cvtepi32_ps(p), _mm256_load_ps(a[b].d)), _mm256_cvtph_ps(_mm_set1_epi16((short) x[b].d)), s);
            };
            int b = 0;
            for (; b + 1 < nb; b += 2) { s0 = add(b, s0); s1 = add(b + 1, s1); }
            if (b < nb) s0 = add(b, s0);
            s0 = _mm256_add_ps(s0, s1);
            __m128 h = _mm_add_ps(_mm256_castps256_ps128(s0), _mm256_extractf128_ps(s0, 1));
            h = _mm_hadd_ps(h, h); cols[j][r] = _mm_cvtss_f32(_mm_hadd_ps(h, h));
        }
    }
}
static_assert((1 << 16) / sizeof(block_iq4_nl) * sizeof(act_one) <= HEY_WS_SLOT, "workspace too small");

typedef void (*window_t)(const char *, size_t, int64_t, int64_t, int64_t, const char * const *, float * const *, int, hey_ws *);

static window_t pick(const ggml_tensor * dst, int64_t nrows) {
    const ggml_tensor * w = dst->src[0], * a = dst->src[1];
    if (dst->type != GGML_TYPE_F32 || w->extra != NULL || a->type != GGML_TYPE_F32 || a->nb[0] != sizeof(float) || w->nb[1] > (1 << 16)) return NULL;
    static const bool off = getenv("HEY_MM") != NULL && atoi(getenv("HEY_MM")) == 0;
    if (off) return NULL;
    if (nrows < HEY_MIN_ROWS) return w->type == GGML_TYPE_IQ4_NL ? window_one_iq4_nl : NULL;
    switch (w->type) {
        case GGML_TYPE_IQ4_NL: return window<fmt_iq4_nl>;
        case GGML_TYPE_Q8_0:   return window<fmt_q8_0>;
        case GGML_TYPE_IQ4_XS: return window<fmt_iq4_xs>;
        default:               return NULL;
    }
}

static hey_ws * slot(char * base, int ith) { return (hey_ws *) (GGML_PAD((uintptr_t) base, 64) + (size_t) ith * HEY_WS_SLOT); }

bool hey_supported(const ggml_tensor * dst) { return pick(dst, HEY_MIN_ROWS) != NULL; }

bool hey_mul_mat(const ggml_compute_params * params, ggml_tensor * dst) {
    const ggml_tensor * w = dst->src[0], * a = dst->src[1];
    const int64_t n1 = ggml_nrows(a);
    const window_t run = pick(dst, n1);
    if (!run || w->ne[2] != 1 || w->ne[3] != 1) return false;

    const int ith = params->ith, nth = params->nth;
    const ggml_type at = ggml_get_type_traits_cpu(w->type)->vec_dot_type;
    const ggml_from_float_t from_float = ggml_get_type_traits_cpu(at)->from_float;
    const size_t row = ggml_row_size(at, a->ne[0]);
    char * wd = (char *) params->wdata;
    auto at_row = [&](const ggml_tensor * t, int64_t i) {
        return (char *) t->data + (i % a->ne[1]) * t->nb[1] + (i / a->ne[1] % a->ne[2]) * t->nb[2] + (i / a->ne[1] / a->ne[2]) * t->nb[3];
    };
    for (int64_t i = n1 * ith / nth; i < n1 * (ith + 1) / nth; i++) from_float((const float *) at_row(a, i), wd + i * row, a->ne[0]);
    if (ith == 0) ggml_threadpool_chunk_set(params->threadpool, 0);
    ggml_barrier(params->threadpool);

    hey_ws * ws = slot(wd + GGML_PAD(row * n1, 64), ith);
    const int64_t ng = (w->ne[1] + GROUP - 1) / GROUP, nw = (n1 + ACT_ROWS - 1) / ACT_ROWS;
    for (int64_t c; (c = ggml_threadpool_chunk_add(params->threadpool, 1)) < ng * nw; ) {
        const int64_t g = c % ng, j0 = c / ng * ACT_ROWS;
        const int na = (int) std::min<int64_t>(ACT_ROWS, n1 - j0);
        const char * acts[ACT_ROWS]; float * cols[ACT_ROWS];
        for (int j = 0; j < na; j++) { acts[j] = wd + (j0 + j) * row; cols[j] = (float *) at_row(dst, j0 + j); }
        run((const char *) w->data, w->nb[1], g * GROUP, std::min(w->ne[1], (g + 1) * GROUP), w->ne[0], acts, cols, na, ws);
    }
    return true;
}

bool hey_expert(const ggml_compute_params * params, ggml_tensor * dst, int64_t cur_a, int64_t cne1, const int32_t * er, char * scratch, void * counter) {
    const window_t run = pick(dst, cne1);
    if (!run) return false;
    const ggml_tensor * w = dst->src[0], * a = dst->src[1];
    const size_t row = ggml_row_size(ggml_get_type_traits_cpu(w->type)->vec_dot_type, a->ne[0]);
    hey_ws * ws = slot(scratch, params->ith);
    const int64_t ng = (w->ne[1] + GROUP - 1) / GROUP, nw = (cne1 + ACT_ROWS - 1) / ACT_ROWS;
    for (int64_t c = params->ith; c < ng * nw; c = __atomic_fetch_add((int *) counter, 1, __ATOMIC_RELAXED)) {
        const int64_t g = c % ng, j0 = c / ng * ACT_ROWS;
        const int na = (int) std::min<int64_t>(ACT_ROWS, cne1 - j0);
        const char * acts[ACT_ROWS]; float * cols[ACT_ROWS];
        for (int j = 0; j < na; j++) {
            const int64_t id = er[2 * (j0 + j)], i2 = er[2 * (j0 + j) + 1];
            acts[j] = (const char *) params->wdata + (id % a->ne[1] + i2 * a->ne[1]) * row;
            cols[j] = (float *) ((char *) dst->data + id * dst->nb[1] + i2 * dst->nb[2]);
        }
        run((const char *) w->data + cur_a * w->nb[2], w->nb[1], g * GROUP, std::min(w->ne[1], (g + 1) * GROUP), w->ne[0], acts, cols, na, ws);
    }
    return true;
}
