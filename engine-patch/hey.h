#pragma once
#define HEY_WS_SLOT  (512 * 1024) // the same as TILED_WS_SLOT
#define HEY_MIN_ROWS 4            // below this: one row at a time
bool hey_supported(const struct ggml_tensor * dst);
bool hey_mul_mat(const struct ggml_compute_params * params, struct ggml_tensor * dst);
bool hey_expert(const struct ggml_compute_params * params, struct ggml_tensor * dst, int64_t cur_a, int64_t cne1,
                const int32_t * expert_rows, char * scratch, void * counter);
