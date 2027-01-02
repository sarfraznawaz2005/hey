// One new word, several query heads that share one key/value row (MLA, GQA): the 16-bit rows are
// turned into floats once for a small block, and all heads use that block. Included by ops.cpp. HEY_ATTN=0 turns it off.
#if defined(__AVX2__) && defined(__FMA__) && defined(__F16C__)
#include <vector>
#define HEY_AT 24 // rows in a block, a multiple of 3

static inline float hey_hsum(__m256 v) {
    __m128 x = _mm_add_ps(_mm256_castps256_ps128(v), _mm256_extractf128_ps(v, 1));
    x = _mm_add_ps(x, _mm_movehl_ps(x, x));
    return _mm_cvtss_f32(_mm_add_ss(x, _mm_shuffle_ps(x, x, 1)));
}

// scores of H heads with 3 keys
template <int H> static inline void hey_dot3(const float * q, int64_t dk, const float * k, float * s) {
    __m256 a[H][3];
    for (int h = 0; h < H; h++) for (int j = 0; j < 3; j++) a[h][j] = _mm256_setzero_ps();
    for (int64_t d = 0; d < dk; d += 8) {
        const __m256 k0 = _mm256_loadu_ps(k + d), k1 = _mm256_loadu_ps(k + dk + d), k2 = _mm256_loadu_ps(k + 2*dk + d);
        for (int h = 0; h < H; h++) {
            const __m256 x = _mm256_loadu_ps(q + h*dk + d);
            a[h][0] = _mm256_fmadd_ps(x, k0, a[h][0]);
            a[h][1] = _mm256_fmadd_ps(x, k1, a[h][1]);
            a[h][2] = _mm256_fmadd_ps(x, k2, a[h][2]);
        }
    }
    for (int h = 0; h < H; h++) for (int j = 0; j < 3; j++) s[h*HEY_AT + j] = hey_hsum(a[h][j]);
}

// out[h] += sum of w[h][t] * value[t]; vt is laid out as [16 numbers of each row][row]
template <int H> static inline void hey_mix(const float * w, const float * vt, int64_t dv, float * out) {
    for (int64_t d = 0; d < dv; d += 16, vt += 16*HEY_AT) {
        __m256 a[H][2];
        for (int h = 0; h < H; h++) { a[h][0] = _mm256_loadu_ps(out + h*dv + d); a[h][1] = _mm256_loadu_ps(out + h*dv + d + 8); }
        for (int t = 0; t < HEY_AT; t++) {
            const __m256 v0 = _mm256_loadu_ps(vt + t*16), v1 = _mm256_loadu_ps(vt + t*16 + 8);
            for (int h = 0; h < H; h++) {
                const __m256 x = _mm256_broadcast_ss(w + h*HEY_AT + t);
                a[h][0] = _mm256_fmadd_ps(x, v0, a[h][0]);
                a[h][1] = _mm256_fmadd_ps(x, v1, a[h][1]);
            }
        }
        for (int h = 0; h < H; h++) { _mm256_storeu_ps(out + h*dv + d, a[h][0]); _mm256_storeu_ps(out + h*dv + d + 8, a[h][1]); }
    }
}

// true = hey_attn can do this one. src[5] = the row list of a cache with several chats (llama-server with more than one slot)
static bool hey_attn_ok(const ggml_tensor * dst) {
    const ggml_tensor * q = dst->src[0], * k = dst->src[1], * v = dst->src[2], * mask = dst->src[3];
    const int64_t DK = k->ne[0], DV = v->ne[0], nh = q->ne[2], nkv = k->ne[2];
    float max_bias, softcap;
    memcpy(&max_bias, (float *) dst->op_params + 1, 4); memcpy(&softcap, (float *) dst->op_params + 2, 4);
    const char * off = getenv("HEY_ATTN");
    return !((off && *off == '0') || k->type != GGML_TYPE_F16 || v->type != GGML_TYPE_F16 || nkv != v->ne[2] || nh < 2*nkv || nh % nkv ||
        DK % 8 || DV % 16 || max_bias != 0 || softcap != 0 || dst->src[4] || dst->src[6] || (dst->src[5] && ! mask) ||
        (mask && mask->type != GGML_TYPE_F16));
}

// The part [ic0, ic1) of the keys (or of the row list) for all heads; writes what ggml_flash_attn_ext_reduce_partials wants. false = not for this code
static bool hey_attn(ggml_tensor * dst, int64_t ic0, int64_t ic1, float * partials, int64_t stride) {
    if (! hey_attn_ok(dst)) return false;
    const ggml_tensor * q = dst->src[0], * k = dst->src[1], * v = dst->src[2], * mask = dst->src[3];
    const int32_t * rows = dst->src[5] ? (const int32_t *) dst->src[5]->data : nullptr;
    const int64_t DK = k->ne[0], DV = v->ne[0], nh = q->ne[2], nkv = k->ne[2];
    float scale; memcpy(&scale, (float *) dst->op_params, 4);
    const int64_t G = nh / nkv;
    static thread_local std::vector<float> mem;
    const size_t need = G*DK + HEY_AT*DK + HEY_AT*DV + G*HEY_AT + G*DV + 2*G + 16;
    if (mem.size() < need) mem.resize(need);
    float * Q = (float *) (((uintptr_t) mem.data() + 31) & ~(uintptr_t) 31);
    float * K = Q + G*DK, * V = K + HEY_AT*DK, * W = V + HEY_AT*DV, * O = W + G*HEY_AT, * M = O + G*DV, * S = M + G;
    for (int64_t g = 0; g < nkv; g++) {
        for (int64_t h = 0; h < G; h++) {
            const float * p = (const float *) ((const char *) q->data + (g*G + h)*q->nb[2]);
            for (int64_t d = 0; d < DK; d++) Q[h*DK + d] = p[d]*scale;
            M[h] = -INFINITY; S[h] = 0;
        }
        memset(O, 0, G*DV*sizeof(float));
        for (int64_t c = ic0; c < ic1; c += HEY_AT) {
            const int n = (int) std::min<int64_t>(HEY_AT, ic1 - c);
            bool any = !mask;
            for (int64_t h = 0; mask && h < (mask->ne[2] > 1 ? G : 1) && !any; h++) {
                const ggml_fp16_t * mp = (const ggml_fp16_t *) ((const char *) mask->data + ((g*G + h) % mask->ne[2])*mask->nb[2]);
                for (int t = 0; t < n; t++) any |= mp[c + t] != 0xfc00; // -infinity
            }
            if (!any) continue;
            for (int t = 0; t < HEY_AT; t++) {
                const int64_t r = t >= n ? -1 : rows ? rows[c + t] : c + t;
                if (r < 0) { memset(K + t*DK, 0, DK*4); for (int64_t d = 0; d < DV; d += 16) memset(V + d*HEY_AT + t*16, 0, 64); continue; }
                const ggml_fp16_t * kp = (const ggml_fp16_t *) ((const char *) k->data + r*k->nb[1] + g*k->nb[2]);
                const ggml_fp16_t * vp = (const ggml_fp16_t *) ((const char *) v->data + r*v->nb[1] + g*v->nb[2]);
                for (int64_t d = 0; d < DK; d += 8) _mm256_storeu_ps(K + t*DK + d, _mm256_cvtph_ps(_mm_loadu_si128((const __m128i *) (kp + d))));
                for (int64_t d = 0; d < DV; d += 8) _mm256_storeu_ps(V + d/16*16*HEY_AT + t*16 + d%16, _mm256_cvtph_ps(_mm_loadu_si128((const __m128i *) (vp + d))));
            }
            for (int64_t h = 0; h < G; h += 4) for (int t = 0; t < HEY_AT; t += 3) switch (std::min<int64_t>(4, G - h)) {
                case 4: hey_dot3<4>(Q + h*DK, DK, K + t*DK, W + h*HEY_AT + t); break;
                case 3: hey_dot3<3>(Q + h*DK, DK, K + t*DK, W + h*HEY_AT + t); break;
                case 2: hey_dot3<2>(Q + h*DK, DK, K + t*DK, W + h*HEY_AT + t); break;
                default: hey_dot3<1>(Q + h*DK, DK, K + t*DK, W + h*HEY_AT + t);
            }
            for (int64_t h = 0; h < G; h++) {
                float * w = W + h*HEY_AT, top = M[h];
                const ggml_fp16_t * mp = mask ? (const ggml_fp16_t *) ((const char *) mask->data + ((g*G + h) % mask->ne[2])*mask->nb[2]) : nullptr;
                for (int t = 0; t < HEY_AT; t++) {
                    w[t] = t >= n || (rows && rows[c + t] < 0) ? -INFINITY : mp ? w[t] + GGML_CPU_FP16_TO_FP32(mp[c + t]) : w[t];
                    top = std::max(top, w[t]);
                }
                if (top == -INFINITY) { memset(w, 0, HEY_AT*4); continue; }
                if (top > M[h]) {
                    const float f = expf(M[h] - top);
                    ggml_vec_scale_f32(DV, O + h*DV, f); S[h] *= f; M[h] = top;
                }
                __m256 sum = _mm256_setzero_ps();
                for (int t = 0; t < HEY_AT; t += 8) {
                    const __m256 x = _mm256_loadu_ps(w + t), e = _mm256_and_ps(ggml_v_expf(_mm256_max_ps(_mm256_sub_ps(x, _mm256_set1_ps(top)), _mm256_set1_ps(-100.f))),
                                                                        _mm256_cmp_ps(x, _mm256_set1_ps(-INFINITY), _CMP_NEQ_OQ));
                    _mm256_storeu_ps(w + t, e); sum = _mm256_add_ps(sum, e);
                }
                S[h] += hey_hsum(sum);
            }
            for (int64_t h = 0; h < G; h += 4) switch (std::min<int64_t>(4, G - h)) {
                case 4: hey_mix<4>(W + h*HEY_AT, V, DV, O + h*DV); break;
                case 3: hey_mix<3>(W + h*HEY_AT, V, DV, O + h*DV); break;
                case 2: hey_mix<2>(W + h*HEY_AT, V, DV, O + h*DV); break;
                default: hey_mix<1>(W + h*HEY_AT, V, DV, O + h*DV);
            }
        }
        for (int64_t h = 0; h < G; h++) {
            float * p = partials + (g*G + h)*stride;
            p[0] = M[h]; p[1] = S[h]; memcpy(p + 2, O + h*DV, DV*sizeof(float));
        }
    }
    return true;
}
#else
static bool hey_attn_ok(const ggml_tensor *) { return false; }
static bool hey_attn(ggml_tensor *, int64_t, int64_t, float *, int64_t) { return false; }
#endif
