// Native finite-relation comparator. Fact reads, query evaluation and the
// complete TSV answer write belong to the caller's whole-process timer.
// These range-restricted rules only copy input IDs, so finite 32-bit sorts
// preserve their least fixed point on the benchmark's unsigned facts.
#include <z3++.h>
#include <array>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <map>
#include <stdexcept>
#include <string>
#include <vector>

using namespace z3;

static void write_row(const expr& row, unsigned arity, std::ostream& out) {
    std::array<uint32_t, 3> values{};
    unsigned seen = 0;
    const unsigned count = row.is_and() ? row.num_args() : 1;
    for (unsigned i = 0; i < count; ++i) {
        expr equality = row.is_and() ? row.arg(i) : row;
        if (!equality.is_eq()) throw std::runtime_error("non-enumerated answer");
        expr variable = equality.arg(0), value = equality.arg(1);
        if (!variable.is_var()) std::swap(variable, value);
        if (!variable.is_var() || !value.is_numeral()) throw std::runtime_error("non-ground answer");
        unsigned column = Z3_get_index_value(variable.ctx(), variable);
        if (column >= arity || (seen & (1u << column))) throw std::runtime_error("invalid answer column");
        values[column] = value.get_numeral_uint();
        seen |= 1u << column;
    }
    if (seen != (1u << arity) - 1) throw std::runtime_error("missing answer column");
    for (unsigned i = 0; i < arity; ++i) { if (i) out << '\t'; out << values[i]; }
    out << '\n';
}

int main(int argc, char** argv) {
    try {
        if (argc != 4) throw std::runtime_error("usage: z3_datalog QUERY FACT_DIR OUT_DIR");
        unsigned major, minor, build, revision;
        Z3_get_version(&major, &minor, &build, &revision);
        if (major != 4 || minor != 16 || build != 0) throw std::runtime_error("requires Z3 4.16.0");
        const std::string query = argv[1];
        context ctx;
        fixedpoint fp(ctx);
        params options(ctx);
        options.set("engine", "datalog");
        fp.set(options);
        const sort number = ctx.bv_sort(32), boolean = ctx.bool_sort();
        std::map<std::string, func_decl> relations;
        std::vector<std::string> inputs;
        auto relation = [&](const char* name, unsigned arity, bool input = false) -> func_decl {
            sort_vector arguments(ctx);
            for (unsigned i = 0; i < arity; ++i) arguments.push_back(number);
            func_decl declaration = ctx.function(name, arguments, boolean);
            fp.register_relation(declaration);
            relations.emplace(name, declaration);
            if (input) inputs.emplace_back(name);
            return declaration;
        };
        const expr x = ctx.bv_const("x", 32), y = ctx.bv_const("y", 32), z = ctx.bv_const("z", 32);
        const expr u = ctx.bv_const("u", 32), g = ctx.bv_const("g", 32), h = ctx.bv_const("h", 32), r = ctx.bv_const("r", 32);
        expr_vector variables(ctx);
        for (const expr& variable : {x,y,z,u,g,h,r}) variables.push_back(variable);
        auto rule = [&](const expr& head, const expr& body) {
            expr quantified = forall(variables, implies(body, head));
            fp.add_rule(quantified, ctx.str_symbol(""));
        };
        std::string output;
        if (query == "blast" || query == "affected") {
            auto dep = relation(query == "blast" ? "depends" : "dep", 2, true);
            auto seed = relation(query == "blast" ? "vulnerable" : "changed", 1, true);
            auto affected = relation("affected", 1);
            rule(affected(x), seed(x));
            rule(affected(x), dep(x,y) && affected(y));
            output = "affected";
        } else if (query == "blast-closure" || query == "closure") {
            auto edge = relation(query == "closure" ? "edge" : "depends", 2, true);
            output = query == "closure" ? "path" : "reaches";
            auto path = relation(output.c_str(), 2);
            rule(path(x,y), edge(x,y));
            rule(path(x,z), path(x,y) && edge(y,z));
        } else if (query == "access") {
            auto in_group = relation("in_group", 2, true);
            auto subgroup = relation("subgroup", 2, true);
            auto role_of = relation("role_of", 2, true);
            auto user_role = relation("user_role", 2, true);
            auto grants = relation("grants", 2, true);
            auto member = relation("member", 2);
            auto access = relation("can_access", 2);
            rule(member(u,g), in_group(u,g));
            rule(member(u,g), member(u,h) && subgroup(h,g));
            rule(access(u,x), member(u,g) && role_of(g,r) && grants(r,x));
            rule(access(u,x), user_role(u,r) && grants(r,x));
            output = "can_access";
        } else if (query == "samegen") {
            auto par = relation("par", 2, true);
            auto sg = relation("sg", 2);
            rule(sg(x,y), par(x,z) && par(y,z));
            rule(sg(x,y), par(x,g) && sg(g,h) && par(y,h));
            output = "sg";
        } else if (query == "triangle" || query == "triangle3") {
            auto edge = relation("edge", 2, true);
            output = query == "triangle" ? "tri" : "tri3";
            auto triangle = relation(output.c_str(), query == "triangle" ? 2 : 3);
            expr head = query == "triangle" ? triangle(x,y) : triangle(x,y,z);
            rule(head, edge(x,y) && edge(y,z) && edge(z,x));
        } else throw std::runtime_error("unsupported positive query");
        for (const std::string& name : inputs) {
            auto declaration = relations.at(name);
            std::ifstream file(std::filesystem::path(argv[2]) / (name + ".facts"));
            if (!file) throw std::runtime_error("missing fact file");
            std::array<unsigned, 3> values{};
            const unsigned arity = declaration.arity();
            while (file >> values[0]) {
                for (unsigned i = 1; i < arity; ++i) {
                    if (!(file >> values[i])) throw std::runtime_error("truncated fact");
                }
                fp.add_fact(declaration, values.data());
            }
            if (!file.eof()) throw std::runtime_error("invalid fact");
        }
        func_decl_vector outputs(ctx);
        outputs.push_back(relations.at(output));
        check_result status = fp.query(outputs);
        if (status == unknown) throw std::runtime_error(fp.reason_unknown());
        std::filesystem::create_directories(argv[3]);
        std::ofstream file(std::filesystem::path(argv[3]) / (output + ".csv"));
        if (!file) throw std::runtime_error("cannot write answer");
        if (status == sat) {
            const expr answer = fp.get_answer();
            const unsigned arity = relations.at(output).arity();
            if (answer.is_or()) {
                for (unsigned i = 0; i < answer.num_args(); ++i) write_row(answer.arg(i), arity, file);
            } else write_row(answer, arity, file);
        }
        file.flush();
        if (!file) throw std::runtime_error("answer write failed");
        std::cerr << "Z3 " << major << '.' << minor << '.' << build << '\n';
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n'; return 1;
    }
}
