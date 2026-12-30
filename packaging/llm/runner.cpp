// Single request, CPU-only. No server, tool calls, command arguments or model discovery.
#include "llama.h"
#include <algorithm>
#include <cstdio>
#include <string>
#include <thread>
#include <vector>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

int main() {
#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
#endif
    char input[16385];
    const auto n = std::fread(input, 1, sizeof(input), stdin);
    if (!n || n == sizeof(input) || std::ferror(stdin)) return 1;
    llama_backend_init();
    auto params = llama_model_default_params();
    params.n_gpu_layers = 0;
    auto *model = llama_model_load_from_file("model.gguf", params);
    if (!model) return 2;
    const auto *vocab = llama_model_get_vocab(model);
    std::vector<llama_token> tokens(4096);
    const int count = llama_tokenize(vocab, input, int(n), tokens.data(), int(tokens.size()), false, true);
    if (count <= 0 || count > 3840) return 3;
    auto options = llama_context_default_params();
    options.n_ctx = count + 192;
    options.n_batch = std::max(count, 64);
    options.n_threads = options.n_threads_batch = std::clamp(std::thread::hardware_concurrency(), 1u, 6u);
    auto *ctx = llama_init_from_model(model, options);
    if (!ctx) return 4;
    auto *sampler = llama_sampler_chain_init(llama_sampler_chain_default_params());
    llama_sampler_chain_add(sampler, llama_sampler_init_penalties(64, 1.12f, 0, 0));
    llama_sampler_chain_add(sampler, llama_sampler_init_greedy());
    auto batch = llama_batch_get_one(tokens.data(), count);
    llama_token token;
    for (int i = 0; i < 192; ++i) {
        if (llama_decode(ctx, batch)) return 5;
        token = llama_sampler_sample(sampler, ctx, -1);
        if (llama_vocab_is_eog(vocab, token)) break;
        char piece[512];
        const int len = llama_token_to_piece(vocab, token, piece, sizeof(piece), 0, false);
        if (len < 0 || std::fwrite(piece, 1, len, stdout) != size_t(len)) return 6;
        std::fflush(stdout);
        batch = llama_batch_get_one(&token, 1);
    }
    llama_sampler_free(sampler);
    llama_free(ctx);
    llama_model_free(model);
    llama_backend_free();
    return 0;
}
