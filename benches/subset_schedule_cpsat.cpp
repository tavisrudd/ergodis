// Direct port of the Boolean CP-SAT subset and resource-choice models.
#include "subset_schedule_common.hpp"
#include <cmath>
#include "ortools/sat/cp_model.h"
#include "ortools/sat/cp_model_solver.h"
#include "ortools/base/version.h"
using namespace operations_research;
using namespace operations_research::sat;

static Result operation(const Instance& i, int workers, double limit, const std::string& encoding, bool probe_workers) {
    Result r;
    CpuClock cpu;
    auto a = Clock::now();
    CpModelBuilder model;
    auto b = Clock::now();
    std::vector<std::vector<BoolVar>> choices;
    if (i.kind == "subset_sum") {
        choices.emplace_back();
        LinearExpr sum;
        for (size_t j=0;j<i.weights.size();++j) {
            auto x = model.NewBoolVar().WithName("x"+std::to_string(j));
            choices[0].push_back(x);
            sum += i.weights[j]*x;
        }
        model.AddEquality(sum, i.target);
    } else {
        for (size_t d=0;d<i.families.size();++d) {
            choices.emplace_back();
            for (size_t o=0;o<i.families[d].size();++o)
                choices.back().push_back(model.NewBoolVar().WithName("x"+std::to_string(d)+"_"+std::to_string(o)));
            if (encoding == "linear") {
                LinearExpr total;
                for (auto x : choices.back()) total += x;
                model.AddLessOrEqual(total,1);
            } else model.AddAtMostOne(choices.back());
        }
        for (size_t c=0;c<i.capacities.size();++c) {
            LinearExpr sum;
            for (size_t d=0;d<choices.size();++d) for (size_t o=0;o<choices[d].size();++o)
                sum += i.families[d][o][c]*choices[d][o];
            model.AddLessOrEqual(sum, i.capacities[c]);
        }
        LinearExpr served;
        for (const auto& row : choices) for (auto x : row) served += x;
        model.Maximize(served);
    }
    Model engine;
    SatParameters params;
    params.set_num_search_workers(workers);
    params.set_random_seed(0);
    params.set_max_time_in_seconds(limit);
    if (probe_workers) {
        params.set_log_search_progress(true);
        params.set_log_to_stdout(false);
        params.set_log_to_response(true);
    }
    engine.Add(NewSatParameters(params));
    auto c = Clock::now();
    const auto response = SolveCpModel(model.Build(), &engine);
    auto d = Clock::now();
    r.exact = response.status() == CpSolverStatus::OPTIMAL || response.status() == CpSolverStatus::INFEASIBLE;
    bool feasible = response.status() == CpSolverStatus::OPTIMAL || response.status() == CpSolverStatus::FEASIBLE;
    r.has_answer = feasible || (i.kind == "subset_sum" && response.status() == CpSolverStatus::INFEASIBLE);
    r.answer = i.kind == "subset_sum" ? (feasible ? 1 : 0) : static_cast<int>(std::llround(response.objective_value()));
    if (feasible) for (size_t row=0;row<choices.size();++row) for (size_t o=0;o<choices[row].size();++o)
        if (SolutionBooleanValue(response,choices[row][o])) r.assignment.emplace_back(i.kind == "subset_sum" ? o : row, i.kind == "subset_sum" ? -1 : static_cast<int>(o));
    r.lower = i.kind == "subset_sum" ? (feasible ? 1 : 0) : (feasible ? r.answer : 0);
    const double bound = response.best_objective_bound();
    r.upper = i.kind == "subset_sum" ? (r.exact ? r.answer : 1) :
        (std::isfinite(bound) ? static_cast<int>(std::floor(bound)) : static_cast<int>(i.families.size()));
    r.branches = response.num_branches(); r.conflicts = response.num_conflicts();
    auto e = Clock::now();
    r.setup=ns(a,b); r.construction=ns(b,c); r.solve=ns(c,d); r.extraction=ns(d,e);
    cpu.finish(r);
    if (probe_workers) r.worker_search_log=response.solve_log();
    return r;
}
int main(int argc, char** argv) {
    try {
        if (argc != 6 && argc != 7) throw std::runtime_error("usage: subset_schedule_cpsat INPUT WORKERS LIMIT ENCODING REPETITIONS [probe-workers]");
        const auto input = read_instance(argv[1]);
        int workers=std::stoi(argv[2]), repetitions=std::stoi(argv[5]);
        if ((workers != 1 && workers != 8) || repetitions < 1 || std::stod(argv[3]) <= 0) throw std::runtime_error("invalid run parameters");
        if (std::string(argv[4]) != "pb" && std::string(argv[4]) != "linear") throw std::runtime_error("CP-SAT requires pb or linear encoding");
        const auto version = OrToolsVersionString();
        if (version != "9.14.6206") throw std::runtime_error("unsupported OR-Tools version: "+version);
        for (int n=0;n<repetitions;++n) {
            const auto started=Clock::now();
            auto result=operation(input,workers,std::stod(argv[3]),argv[4],argc == 7 && std::string(argv[6]) == "probe-workers");
            result.compact=compact_output(input,result);
            result.operation=ns(started,Clock::now());
            emit(input,result,"cp-sat",version.c_str(),argv[4],workers,n);
        }
    } catch (const std::exception& e) { std::cerr << e.what() << '\n'; return 1; }
}
