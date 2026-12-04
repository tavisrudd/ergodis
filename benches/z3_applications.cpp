// Direct native Z3 models for the existing application parameters.
#include <z3++.h>
#include <iostream>
#include <string>
#include <vector>
using namespace z3;

static expr parity(context& ctx, const std::vector<expr>& terms) {
    expr result = ctx.bool_val(false);
    for (const expr& term : terms) result = result != term;
    return result;
}

static std::vector<expr> booleans(context& ctx, const char* prefix, unsigned count) {
    std::vector<expr> values;
    values.reserve(count);
    for (unsigned i = 0; i < count; ++i) values.push_back(ctx.bool_const((std::string(prefix) + std::to_string(i)).c_str()));
    return values;
}

static expr cardinality(context& ctx, const std::vector<expr>& values) {
    expr_vector terms(ctx);
    for (const expr& value : values) terms.push_back(ite(value, ctx.int_val(1), ctx.int_val(0)));
    return sum(terms);
}

int main(int argc, char** argv) {
    try {
        if (argc != 5) throw std::runtime_error("usage: z3_applications azure|rdag|qc|vector|tower|hamming PARAM1 PARAM2 REPETITIONS");
        unsigned major, minor, build, revision;
        Z3_get_version(&major, &minor, &build, &revision);
        if (major != 4 || minor != 16 || build != 0) throw std::runtime_error("requires Z3 4.16.0");
        const std::string kind = argv[1];
        const unsigned first = std::stoul(argv[2]), second = std::stoul(argv[3]), repetitions = std::stoul(argv[4]);
        if (!first || !second || !repetitions) throw std::runtime_error("positive parameters required");
        context ctx;
        optimize opt(ctx);
        solver sat_solver(ctx), upper_solver(ctx);
        params options(ctx); options.set("timeout", 10000u);
        opt.set(options); sat_solver.set(options); upper_solver.set(options);
        expr objective = ctx.int_val(0);
        if (kind == "rdag") {
            const unsigned tasks = first * second;
            std::vector<expr> starts;
            starts.reserve(tasks);
            for (unsigned t = 0; t < tasks; ++t) {
                starts.push_back(ctx.int_const(("s" + std::to_string(t)).c_str()));
                opt.add(starts.back() >= 0 && starts.back() < static_cast<int>(tasks));
            }
            for (unsigned t = 0; t < tasks; ++t) {
                const unsigned layer = t / first;
                if (layer) for (unsigned p = (layer - 1) * first; p < layer * first; ++p) opt.add(starts[t] > starts[p]);
                for (unsigned p = 0; p < t; ++p) if ((p % first + p / first) % first == (t % first + t / first) % first) opt.add(starts[t] != starts[p]);
            }
            objective = ctx.int_const("makespan");
            for (const expr& start : starts) opt.add(objective > start);
        } else if (kind == "azure") {
            std::vector<std::vector<expr>> counts;
            for (unsigned k = 0; k < 6; ++k) {
                std::vector<expr> row;
                expr total = ctx.int_val(0);
                for (unsigned m = 0; m < 3; ++m) {
                    row.push_back(ctx.int_const(("x" + std::to_string(k) + "_" + std::to_string(m)).c_str()));
                    opt.add(row.back() >= 0); total = total + row.back();
                }
                opt.add(total <= static_cast<int>(first / 6 + (k < first % 6)));
                counts.push_back(row);
            }
            expr local = ctx.int_val(0), global_zero = ctx.int_val(0), global_one = ctx.int_val(0);
            for (const auto& row : counts) { local = local + row[0]; global_zero = global_zero + row[1]; global_one = global_one + row[2]; }
            for (unsigned k = 0; k < 6; ++k) opt.add(local + 2 * (global_zero + global_one) - (counts[k][0] + counts[k][1] + counts[k][2]) <= static_cast<int>(second));
            opt.add(local <= static_cast<int>(second)); opt.add(global_zero <= static_cast<int>(second)); opt.add(global_one <= static_cast<int>(second));
            objective = local + global_zero + global_one;
        } else if (kind == "qc") {
            const auto values = booleans(ctx, "x", 2 * first);
            for (unsigned p = 0; p < first; ++p) {
                sat_solver.add(values[p] == values[first + p]);
                sat_solver.add(values[p] == values[first + (p + first - 1) % first]);
            }
            sat_solver.add(values[0] || values[first]);
            sat_solver.add(cardinality(ctx, values) == static_cast<int>(second));
        } else if (kind == "vector") {
            const auto selected = booleans(ctx, "n", first);
            const auto coefficients = booleans(ctx, "a", 8 * first * second);
            for (unsigned demand = 0; demand < 8; ++demand) {
                for (unsigned node = 0; node < first; ++node) for (unsigned symbol = 0; symbol < second; ++symbol) {
                    const expr& coefficient = coefficients[demand * first * second + node * second + symbol];
                    sat_solver.add(implies(coefficient, selected[node]));
                }
                for (unsigned row = 0; row < 8; ++row) {
                    std::vector<expr> active;
                    for (unsigned node = 0; node < first; ++node) for (unsigned symbol = 0; symbol < second; ++symbol) if (2 * (node & 3) + (symbol & 1) == row) active.push_back(coefficients[demand * first * second + node * second + symbol]);
                    sat_solver.add(parity(ctx, active) == ctx.bool_val(row == demand));
                }
            }
            upper_solver.add(sat_solver.assertions());
            sat_solver.add(cardinality(ctx, selected) <= 3);
            upper_solver.add(cardinality(ctx, selected) <= 4);
        } else if (kind == "tower") {
            unsigned leaves = 1;
            for (unsigned level = 0; level < first; ++level) {
                if (second > 65536 / leaves) throw std::runtime_error("tower exceeds comparison envelope");
                leaves *= second;
            }
            std::vector<expr> supports;
            std::vector<expr> active[2][2];
            const unsigned columns[] = {1, 2, 1, 2};
            for (unsigned leaf = 0; leaf < leaves; ++leaf) for (unsigned row = 0; row < 4; ++row) {
                std::vector<expr> coefficients;
                const bool fixed = leaf == 0 && row < 2;
                for (unsigned demand = 0; demand < 2; ++demand) {
                    const expr coefficient = fixed ? ctx.bool_val(row == demand) : ctx.bool_const(("a" + std::to_string(leaf) + "_" + std::to_string(row) + "_" + std::to_string(demand)).c_str());
                    coefficients.push_back(coefficient);
                    for (unsigned bit = 0; bit < 2; ++bit) if ((columns[row] >> bit) & 1) active[demand][bit].push_back(coefficient);
                }
                if (!fixed) supports.push_back(coefficients[0] || coefficients[1]);
            }
            for (const auto& demand : active) for (const auto& terms : demand) opt.add(!parity(ctx, terms));
            objective = cardinality(ctx, supports);
        } else if (kind == "hamming") {
            if (first < 2 || first > 8) throw std::runtime_error("Hamming dimension outside comparison envelope");
            const auto functional = booleans(ctx, "u", 2 * first);
            opt.add(cardinality(ctx, functional) > 0);
            std::vector<expr> costs;
            unsigned block = 0;
            for (unsigned pivot = 0; pivot < first; ++pivot) {
                const unsigned count = 1u << (2 * (first - pivot - 1));
                for (unsigned suffix = 0; suffix < count; ++suffix, ++block) {
                    std::vector<expr> active[2];
                    unsigned digits = suffix;
                    for (unsigned row = 0; row < first; ++row) {
                        const unsigned element = row < pivot ? 0 : row == pivot ? 1 : digits & 3;
                        if (row > pivot) digits >>= 2;
                        if (element == 1 || element == 3) active[0].push_back(functional[2 * row]);
                        if (element == 2 || element == 3) active[0].push_back(functional[2 * row + 1]);
                        if (element == 1 || element == 2) active[1].push_back(functional[2 * row + 1]);
                        if (element == 2 || element == 3) active[1].push_back(functional[2 * row]);
                    }
                    for (unsigned coordinate = 0; coordinate < 3; ++coordinate) {
                        const expr coefficient = block == 0 && coordinate == 0 ? ctx.bool_val(true) : ctx.bool_const(("a" + std::to_string(block) + "_" + std::to_string(coordinate)).c_str());
                        if (!(block == 0 && coordinate == 0)) costs.push_back(coefficient);
                        for (unsigned bit = 0; bit < 2; ++bit) if (((coordinate + 1) >> bit) & 1) active[bit].push_back(coefficient);
                    }
                    for (const auto& terms : active) opt.add(!parity(ctx, terms));
                }
            }
            objective = cardinality(ctx, costs);
        } else throw std::runtime_error("unknown application");
        optimize::handle handle = kind == "azure" ? opt.maximize(objective) : opt.minimize(objective);
        long long checksum = 0;
        bool exact = true;
        for (unsigned i = 0; i < repetitions; ++i) {
            if (kind == "qc") {
                const auto result = sat_solver.check();
                if (result == unknown) { exact = false; break; }
                if (result == sat) ++checksum;
            } else if (kind == "vector") {
                if (sat_solver.check() != unsat || upper_solver.check() != sat) { exact = false; break; }
                checksum += 4;
            } else {
                if (opt.check() != sat || !eq(opt.lower(handle), opt.upper(handle)) || !eq(opt.lower(handle), opt.get_model().eval(objective))) { exact = false; break; }
                const auto value = opt.get_model().eval(objective).get_numeral_int64();
                checksum += kind == "hamming" && value > 5 ? 5 : value;
            }
        }
        std::cout << "{\"status\":\"" << (exact ? "ok" : "bounded") << "\",\"checksum\":" << checksum << ",\"repetitions\":" << repetitions << ",\"version\":\"4.16.0\"}\n";
        return 0;
    } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}
