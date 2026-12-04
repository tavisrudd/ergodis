// Shortest-path potentials: on reachable vertices, every feasible distance
// is at most the shortest-path distance. Those distances are simultaneously
// feasible, so maximizing their sum returns the complete minimum-cost map.
#include <z3++.h>
#include <fstream>
#include <iostream>
#include <string>
#include <vector>
#include <array>
#include <filesystem>
using namespace z3;

int main(int argc, char** argv) {
    try {
        if (argc != 4) throw std::runtime_error("usage: z3_route NODES FACT_DIR OUT_DIR");
        const unsigned nodes = std::stoul(argv[1]);
        std::vector<std::array<unsigned, 3>> links;
        std::vector<std::vector<unsigned>> successors(nodes);
        std::ifstream input(std::filesystem::path(argv[2]) / "link.facts");
        std::array<unsigned, 3> link{};
        while (input >> link[0] >> link[1] >> link[2]) {
            if (link[0] >= nodes || link[1] >= nodes) throw std::runtime_error("invalid vertex");
            links.push_back(link); successors[link[0]].push_back(link[1]);
        }
        if (!input.eof()) throw std::runtime_error("invalid links");
        std::ifstream sources_file(std::filesystem::path(argv[2]) / "source.facts");
        std::vector<unsigned> sources, reachable;
        std::vector<bool> seen(nodes, false);
        unsigned source;
        while (sources_file >> source) {
            if (source >= nodes) throw std::runtime_error("invalid source");
            sources.push_back(source);
            if (!seen[source]) { seen[source] = true; reachable.push_back(source); }
        }
        if (!sources_file.eof()) throw std::runtime_error("invalid sources");
        // Reachability alone does not compute any minimum cost; it excludes
        // unbounded potentials of vertices the query does not return.
        for (unsigned i = 0; i < reachable.size(); ++i) for (unsigned next : successors[reachable[i]]) {
            if (!seen[next]) { seen[next] = true; reachable.push_back(next); }
        }
        context ctx;
        optimize opt(ctx);
        params options(ctx); options.set("timeout", 300000u); opt.set(options);
        std::vector<expr> distances;
        distances.reserve(nodes);
        expr_vector objective(ctx);
        for (unsigned i = 0; i < nodes; ++i) {
            distances.push_back(ctx.int_const(("d" + std::to_string(i)).c_str()));
            if (seen[i]) { opt.add(distances.back() >= 0); objective.push_back(distances.back()); }
        }
        for (unsigned start : sources) opt.add(distances[start] == 0);
        for (const auto& edge : links) if (seen[edge[0]]) opt.add(distances[edge[1]] <= distances[edge[0]] + static_cast<int>(edge[2]));
        const expr total = sum(objective);
        const auto handle = opt.maximize(total);
        if (opt.check() != sat || !eq(opt.lower(handle), opt.upper(handle))) throw std::runtime_error("incomplete optimum");
        const auto model = opt.get_model();
        if (!eq(model.eval(total), opt.lower(handle))) throw std::runtime_error("objective/model mismatch");
        std::filesystem::create_directories(argv[3]);
        std::ofstream output(std::filesystem::path(argv[3]) / "cost.csv");
        for (unsigned i = 0; i < nodes; ++i) if (seen[i]) output << i << '\t' << model.eval(distances[i]).get_numeral_uint64() << '\n';
        output.flush();
        if (!output) throw std::runtime_error("cannot write costs");
        return 0;
    } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}
