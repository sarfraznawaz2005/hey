// Many MUL_MAT / MUL_MAT_ID ops of different sizes. "test x.bin" writes the results; "test x.bin check" compares with that file.
// build.sh writes them with the fast code off and compares with it on.
#include "ggml.h"
#include "ggml-cpu.h"
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>
// inputs that become -127 everywhere (odd rows) or +127 except one (even rows)
static void at_limit(bool on, ggml_tensor * a) {
    if (on) for (int64_t i = 0; i < ggml_nelements(a); i++) ((float *) a->data)[i] = i % a->ne[0] == 0 && i / a->ne[0] % 2 == 0 ? -2.0001f : 2.f;
}

int main(int c, char ** v) {
    const bool check = c > 2; int cases = 0, bad = 0; double worst = 0;
    FILE * f = fopen(v[1], check ? "rb" : "wb"); if (!f) return 1; srand(7); ggml_cpu_init();
    const ggml_type ty[] = {GGML_TYPE_IQ4_NL, GGML_TYPE_Q8_0, GGML_TYPE_IQ4_XS, GGML_TYPE_Q4_K, GGML_TYPE_Q5_K, GGML_TYPE_Q6_K};
    for (ggml_type t : ty) for (int k : {256, 768, 1504, 1536, 2688}) for (int r : {16, 40, 200, 517}) for (int n : {1, 2, 3, 4, 5, 9, 17, 130, 300}) for (int moe = 0; moe < 2; moe++) {
        if (k % ggml_blck_size(t)) continue;
        std::vector<char> mem(64u << 20); ggml_init_params p = {mem.size(), mem.data(), false}; ggml_context * x = ggml_init(p);
        const int ex = moe ? 4 : 1;
        ggml_tensor * w = ggml_new_tensor_3d(x, t, k, r, ex);
        std::vector<float> src((size_t) k * 23); const int kind = rand() % 3; // random, or extreme values
        for (auto & s : src) s = kind == 0 ? rand() / (float) RAND_MAX - 0.5f : kind == 1 ? (rand() & 1 ? 1.f : -1.f) : 1.f + (rand() % 100) * 0.001f;
        std::vector<float> im(k, 1.f); const size_t rs = ggml_row_size(t, k); std::vector<char> q(rs * 23); ggml_quantize_chunk(t, src.data(), q.data(), 0, 23, k, im.data()); for (int i = 0; i < r * ex; i++) memcpy((char *) w->data + i * rs, &q[(i * 7 + i / 23) % 23 * rs], rs);
        // q4_K at the limit of the 16-bit sums: all codes 15, all scales 63 (block: d, dmin, 12 bytes scales, 128 codes)
        const bool limit = t == GGML_TYPE_Q4_K && kind == 1;
        if (limit) for (size_t i = 0; i < ggml_nbytes(w); i++) { const int q = i % 144; ((uint8_t *) w->data)[i] = q >= 4 ? 0xff : q % 2 ? 0x3c : 0; }
        ggml_tensor * o;
        if (!moe) { ggml_tensor * a = ggml_new_tensor_3d(x, GGML_TYPE_F32, k, n, n <= 4 ? 1 : 2); for (int i = 0; i < ggml_nelements(a); i++) ((float *) a->data)[i] = kind == 1 ? (rand() & 1 ? 2.f : -2.f) : rand() / (float) RAND_MAX - 0.4f; at_limit(limit, a); o = ggml_mul_mat(x, w, a); }
        else { ggml_tensor * a = ggml_new_tensor_3d(x, GGML_TYPE_F32, k, 1 + rand() % 2, n); for (int i = 0; i < ggml_nelements(a); i++) ((float *) a->data)[i] = rand() / (float) RAND_MAX - 0.4f;
            at_limit(limit, a);
            ggml_tensor * id = ggml_new_tensor_2d(x, GGML_TYPE_I32, 2, n); for (int i = 0; i < n; i++) { int q = rand() % 4; ((int32_t *) id->data)[2*i] = q; ((int32_t *) id->data)[2*i+1] = (q + 1 + rand() % 3) % 4; } o = ggml_mul_mat_id(x, w, a, id); }
        ggml_cgraph * g = ggml_new_graph(x); ggml_build_forward_expand(g, o); ggml_graph_compute_with_ctx(x, g, 5);
        const size_t no = ggml_nelements(o); const float * y = (const float *) o->data; cases++;
        if (!check) fwrite(y, 4, no, f);
        else {
            std::vector<float> want(no); double top = 0, e = 0; if (fread(want.data(), 4, no, f) != no) return 1;
            for (size_t i = 0; i < no; i++) { top = fmax(top, fabs(want[i])); const double q = fabs(want[i] - y[i]); e = q <= e ? e : q; } // a NaN stays
            e /= top ? top : 1; worst = e <= worst ? worst : e;
            if (!(e < 1e-5)) { bad++; printf("wrong: %s, %d columns, %d rows, %d inputs, experts %d: %g\n", ggml_type_name(t), k, r, n, moe, e); }
        }
        ggml_free(x);
    }
    fclose(f);
    if (check) printf("%d cases, %d wrong, largest difference %.1e\n", cases, bad, worst);
    return bad != 0;
}
