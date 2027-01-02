// The attention of one new word (hey-attn.h): old and new code against an exact result in double precision, and the time of each.
#include "ggml.h"
#include "ggml-cpu.h"
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>
#include <algorithm>
int main() {
    ggml_cpu_init(); srand(7); int cases = 0, bad = 0; double wo = 0, wn = 0;
    struct C { int dk, dv, h, kv; } cs[] = {{576,512,16,1},{576,512,20,1},{128,128,12,4},{64,64,32,8},{64,64,7,1},{128,128,6,2},{96,48,9,3},{64,64,8,8}};
    for (C c : cs) for (int n : {512, 600, 1031, 2560}) for (int th : {1, 4, 6}) for (int mk = 0; mk < 4; mk++) {
        // mk 3: a row list, as in llama-server with several chats: n columns, other rows, some columns empty (-1)
        const int nr = mk < 3 ? n : n == 600 ? 500 : n + 300; std::vector<int32_t> row(n); for (int i = 0; i < n; i++) row[i] = mk < 3 ? i : i % 11 == 3 || i >= n * 3 / 4 ? -1 : (int) ((int64_t) i * 7 % nr);
        std::vector<char> mem(96u << 20); ggml_init_params p = {mem.size(), mem.data(), false}; ggml_context * x = ggml_init(p);
        ggml_tensor * q = ggml_new_tensor_4d(x, GGML_TYPE_F32, c.dk, 1, c.h, 1), * k = ggml_new_tensor_4d(x, GGML_TYPE_F16, c.dk, nr, c.kv, 1), * v = ggml_new_tensor_4d(x, GGML_TYPE_F16, c.dv, nr, c.kv, 1);
        auto rnd = [] { return rand() / (float) RAND_MAX * 2 - 1; };
        const float big = mk == 1 ? 6.f : 1.5f; // flat and sharp scores
        for (int64_t i = 0; i < ggml_nelements(q); i++) ((float *) q->data)[i] = rnd() * big;
        for (ggml_tensor * t : {k, v}) for (int64_t i = 0; i < ggml_nelements(t); i++) ((ggml_fp16_t *) t->data)[i] = ggml_fp32_to_fp16(rnd());
        ggml_tensor * m = nullptr; if (mk) { m = ggml_new_tensor_4d(x, GGML_TYPE_F16, n, 1, 1, 1); for (int i = 0; i < n; i++) ((ggml_fp16_t *) m->data)[i] = ggml_fp32_to_fp16(row[i] < 0 || (mk < 3 && i >= n * 3 / 4) || (mk == 2 && i % 5 == 0) ? -INFINITY : 0.f); }
        const float sc = 1 / sqrtf(c.dk); ggml_tensor * rl = ggml_new_tensor_2d(x, GGML_TYPE_I32, n, 1); memcpy(rl->data, row.data(), n * 4);
        ggml_tensor * o = mk < 3 ? ggml_flash_attn_ext(x, q, k, v, m, sc, 0, 0) : ggml_flash_attn_ext_rows(x, q, k, v, m, rl, sc, 0, 0);
        ggml_cgraph * g = ggml_new_graph(x); ggml_build_forward_expand(g, o);
        ggml_cplan pl = ggml_graph_plan(g, th, nullptr); std::vector<uint8_t> work(pl.work_size + 64); pl.work_data = work.data();
        std::vector<double> want((size_t) c.h * c.dv); double top = 0;
        for (int h = 0; h < c.h; h++) { const int kv = h / (c.h / c.kv); std::vector<double> s(n); double mx = -INFINITY, sum = 0;
            for (int i = 0; i < n; i++) { double a = 0; if (row[i] < 0) { s[i] = -INFINITY; continue; } for (int d = 0; d < c.dk; d++) a += (double) ((float *) q->data)[h*c.dk + d] * ggml_fp16_to_fp32(((ggml_fp16_t *) k->data)[((int64_t) kv*nr + row[i])*c.dk + d]);
                s[i] = a * sc + (m ? ggml_fp16_to_fp32(((ggml_fp16_t *) m->data)[i]) : 0); mx = std::max(mx, s[i]); }
            for (auto & a : s) { a = exp(a - mx); sum += a; }
            for (int i = 0; i < n; i++) if (row[i] >= 0) for (int d = 0; d < c.dv; d++) want[h*c.dv + d] += s[i] / sum * ggml_fp16_to_fp32(((ggml_fp16_t *) v->data)[((int64_t) kv*nr + row[i])*c.dv + d]);
            for (int d = 0; d < c.dv; d++) top = std::max(top, fabs(want[h*c.dv + d])); }
        double e[2];
        for (int nw = 0; nw < 2; nw++) { _putenv(nw ? "HEY_ATTN=1" : "HEY_ATTN=0"); ggml_graph_compute(g, &pl); e[nw] = 0;
            for (size_t i = 0; i < want.size(); i++) { const double y = fabs(((float *) o->data)[i] - want[i]) / top; e[nw] = y <= e[nw] ? e[nw] : y; } }
        cases++; wo = std::max(wo, e[0]); wn = std::max(wn, e[1]);
        if (!(e[1] < 1e-4) || e[1] != e[1]) { bad++; printf("wrong: dk %d dv %d heads %d/%d n %d threads %d mask %d: old %g new %g\n", c.dk, c.dv, c.h, c.kv, n, th, mk, e[0], e[1]); }
        if (th == 4 && mk % 3 == 0 && n == 2560) { double t[2] = {1e9, 1e9}; for (int r = 0; r < 30; r++) for (int nw = 0; nw < 2; nw++) { _putenv(nw ? "HEY_ATTN=1" : "HEY_ATTN=0"); int64_t a = ggml_time_us(); ggml_graph_compute(g, &pl); t[nw] = std::min(t[nw], (ggml_time_us() - a) / 1e3); }
            printf("%s dk %d dv %d heads %d/%d, %d keys: old %.2f ms, new %.2f ms, %.2fx\n", mk ? "row list" : "all rows", c.dk, c.dv, c.h, c.kv, n, t[0], t[1], t[0] / t[1]); }
        ggml_free(x);
    }
    printf("%d cases, %d wrong; largest error old %.1e, new %.1e\n", cases, bad, wo, wn); return bad != 0;
}
