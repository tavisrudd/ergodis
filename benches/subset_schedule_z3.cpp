// Direct ports of the pseudo-Boolean, integer and finite-domain controls.
#include "subset_schedule_common.hpp"
#include <z3++.h>
using namespace z3;

struct StatisticsPresentation {
    std::shared_ptr<context> owner;
    stats value;
    void operator()(Result& r) const {
        std::ostringstream text; text << value; r.statistics=text.str();
    }
};

static Result operation(const Instance& i, int workers, double limit, const std::string& encoding) {
    Result r;
    CpuClock cpu;
    auto a = Clock::now();
    const auto deadline = a + std::chrono::duration_cast<Clock::duration>(std::chrono::duration<double>(limit));
    if (encoding == "fd") set_param("sat.threads",workers);
    else {
        set_param("smt.threads",workers);
        set_param("parallel.enable",workers > 1);
        set_param("parallel.threads.max",workers);
    }
    auto owner=std::make_shared<context>();
    context& ctx=*owner;
    auto b = Clock::now();
    std::vector<expr_vector> choices;
    if (i.kind == "subset_sum") {
        if (encoding != "pb" && encoding != "int" && encoding != "linear") throw std::runtime_error("subset supports pb, int aliases and linear encoding");
        choices.emplace_back(ctx);
        for (size_t j=0;j<i.weights.size();++j) choices[0].push_back(ctx.bool_const(("x"+std::to_string(j)).c_str()));
        solver s(ctx);
        if (encoding == "linear") {
            expr_vector terms(ctx);
            for (unsigned j=0;j<choices[0].size();++j) terms.push_back(ite(choices[0][j],ctx.int_val(i.weights[j]),ctx.int_val(0)));
            s.add(sum(terms) == i.target);
        } else s.add(pbeq(choices[0],i.weights.data(),i.target));
        s.set("timeout",static_cast<unsigned>(limit*1000));
        auto c = Clock::now();
        auto status = s.check();
        auto d = Clock::now();
        r.exact = status != unknown; r.has_answer = r.exact; r.answer = status == sat ? 1 : 0;
        if (status == sat) {
            auto m = s.get_model();
            for (unsigned j=0;j<choices[0].size();++j) if (m.eval(choices[0][j],true).is_true()) r.assignment.emplace_back(j,-1);
        }
        r.lower = r.has_answer ? r.answer : 0; r.upper = r.has_answer ? r.answer : 1;
        auto e = Clock::now();
        r.setup=ns(a,b); r.construction=ns(b,c); r.solve=ns(c,d); r.extraction=ns(d,e);
        cpu.finish(r);
        r.after_output=StatisticsPresentation{owner,s.statistics()};
        r.unknown=status == unknown;
        if (r.unknown) r.reason_unknown=s.reason_unknown();
        return r;
    }
    if (encoding != "pb" && encoding != "int" && encoding != "fd" && encoding != "linear" && encoding != "maxsat") throw std::runtime_error("unsupported encoding");
    for (size_t d=0;d<i.families.size();++d) {
        choices.emplace_back(ctx);
        for (size_t o=0;o<i.families[d].size();++o) choices.back().push_back(ctx.bool_const(("x"+std::to_string(d)+"_"+std::to_string(o)).c_str()));
    }
    expr_vector constraints(ctx), served(ctx), flat(ctx);
    std::vector<int> ones;
    for (const auto& row : choices) {
        std::vector<int> coefficients(row.size(),1);
        if (encoding == "linear") {
            expr_vector indicators(ctx);
            for (auto x : row) indicators.push_back(ite(x,ctx.int_val(1),ctx.int_val(0)));
            constraints.push_back(sum(indicators) <= 1);
        } else constraints.push_back(pble(row,coefficients.data(),1));
    }
    for (size_t c=0;c<i.capacities.size();++c) {
        expr_vector terms(ctx), linear(ctx);
        std::vector<int> coefficients;
        for (size_t d=0;d<i.families.size();++d) for (size_t o=0;o<i.families[d].size();++o) {
            terms.push_back(choices[d][o]); coefficients.push_back(i.families[d][o][c]);
            if (encoding == "int" || encoding == "linear") linear.push_back(ite(choices[d][o],ctx.int_val(i.families[d][o][c]),ctx.int_val(0)));
        }
        constraints.push_back((encoding == "int" || encoding == "linear") ? sum(linear) <= i.capacities[c] : pble(terms,coefficients.data(),i.capacities[c]));
    }
    for (const auto& row : choices) {
        if (encoding == "fd" || encoding == "maxsat") served.push_back(mk_or(row));
        else for (auto x : row) flat.push_back(ite(x,ctx.int_val(1),ctx.int_val(0)));
    }
    auto extract = [&](const model& m) {
        r.assignment.clear();
        for (size_t d=0;d<choices.size();++d) for (unsigned o=0;o<choices[d].size();++o)
            if (m.eval(choices[d][o],true).is_true()) r.assignment.emplace_back(d,o);
        r.answer = r.assignment.size(); r.has_answer = true;
    };
    if (encoding == "fd") {
        solver s(ctx,"QF_FD"); s.add(constraints);
        int lower=0, rejected=i.families.size()+1;
        ones.assign(served.size(),1);
        r.decisions.reserve(32);
        auto c = Clock::now();
        long long extraction = 0;
        while (rejected-lower > 1) {
            auto remaining = std::chrono::duration_cast<std::chrono::nanoseconds>(deadline-Clock::now()).count();
            if (remaining <= 0) break;
            int target=(lower+rejected)/2;
            s.set("timeout",static_cast<unsigned>(std::max(1LL,static_cast<long long>(remaining / 1000000))));
            s.push(); s.add(pbge(served,ones.data(),target));
            auto status=s.check();
            auto extract_start=Clock::now();
            r.decisions.push_back({target,status == unsat ? 0u : status == sat ? 1u : 2u});
            if (status == unknown) {
                r.unknown=true; r.reason_unknown=s.reason_unknown();
            }
            if (status == sat) {
                extract(s.get_model()); lower=r.answer;
                if (lower < target) throw std::runtime_error("finite-domain witness is below the decision target");
            }
            else if (status == unsat) rejected=target;
            extraction += ns(extract_start,Clock::now());
            s.pop();
            if (status == unknown) break;
        }
        auto d = Clock::now();
        r.lower=lower; r.upper=rejected-1; r.exact=rejected == lower+1;
        r.has_answer=true;
        r.setup=ns(a,b); r.construction=ns(b,c); r.solve=ns(c,d)-extraction; r.extraction=extraction+ns(d,Clock::now());
        cpu.finish(r);
        r.after_output=StatisticsPresentation{owner,s.statistics()};
    } else {
        optimize opt(ctx); params options(ctx); options.set("timeout",static_cast<unsigned>(limit*1000)); opt.set(options);
        opt.add(constraints);
        expr objective=encoding == "maxsat" ? ctx.int_val(0) : sum(flat);
        if (encoding == "int") {
            auto total=ctx.int_const("served"); opt.add(total == objective); objective=total;
        }
        auto handle=[&]() {
            if (encoding == "maxsat") {
                auto first=opt.add_soft(served[0],1u);
                for (unsigned j=1;j<served.size();++j) opt.add_soft(served[j],1u);
                return first;
            }
            return opt.maximize(objective);
        }();
        if (encoding == "maxsat") {
            auto remaining=std::chrono::duration_cast<std::chrono::nanoseconds>(deadline-Clock::now()).count();
            if (remaining <= 0) {
                r.upper=i.families.size(); r.unknown=true;
                r.reason_unknown="Construction exhausted the operation limit."; r.statistics="()";
                r.setup=ns(a,b); r.construction=ns(b,Clock::now()); cpu.finish(r);
                return r;
            }
            params bounded(ctx); bounded.set("timeout",static_cast<unsigned>(std::max(1LL,static_cast<long long>(remaining / 1000000)))); opt.set(bounded);
        }
        auto c=Clock::now();
        auto status=opt.check();
        auto d=Clock::now();
        r.lower=0; r.upper=i.families.size();
        if (status == sat) {
            extract(opt.get_model());
            auto lower=opt.lower(handle), upper=opt.upper(handle);
            int lower_value=0, upper_value=0;
            // Served-demand objectives are bounded integers. Inspect numeric
            // bounds directly, without converting solver expressions to text.
            r.exact=lower.is_numeral_i(lower_value) && upper.is_numeral_i(upper_value) && lower_value == upper_value;
            int v;
            if (encoding == "maxsat") {
                if (upper.is_numeral_i(v)) r.lower=static_cast<int>(i.families.size())-v;
                if (lower.is_numeral_i(v)) r.upper=static_cast<int>(i.families.size())-v;
            } else {
                if (lower.is_numeral_i(v)) r.lower=v;
                if (upper.is_numeral_i(v)) r.upper=v;
            }
        }
        auto e=Clock::now();
        r.setup=ns(a,b); r.construction=ns(b,c); r.solve=ns(c,d); r.extraction=ns(d,e);
        cpu.finish(r);
        r.after_output=StatisticsPresentation{owner,opt.statistics()};
        r.unknown=status == unknown;
        if (r.unknown) r.reason_unknown=Z3_optimize_get_reason_unknown(ctx,opt);
    }
    return r;
}
int main(int argc, char** argv) {
    try {
        if (argc != 6 && argc != 7) throw std::runtime_error("usage: subset_schedule_z3 INPUT WORKERS LIMIT ENCODING REPETITIONS [probe-workers]");
        unsigned major,minor,build,revision; Z3_get_version(&major,&minor,&build,&revision);
        if (major != 4 || minor != 16 || build != 0) throw std::runtime_error("requires Z3 4.16.0");
        const auto input=read_instance(argv[1]);
        int workers=std::stoi(argv[2]), repetitions=std::stoi(argv[5]);
        if ((workers != 1 && workers != 8) || repetitions < 1 || std::stod(argv[3]) <= 0) throw std::runtime_error("invalid run parameters");
        if (input.kind == "subset_sum" && (std::string(argv[4]) == "maxsat" || std::string(argv[4]) == "fd")) {
            std::cout << "{\"status\":\"refused\",\"clock\":\"compact-output-refused\",\"result_format\":\"subset-schedule-answer.le.v1\",\"compact_bytes\":0,\"answer\":null,\"assignment\":[],\"reason\":\"Served-demand optimization and finite-domain decision ports require scheduler families.\"}" << std::endl;
            return 0;
        }
        for (int n=0;n<repetitions;++n) {
            const auto started=Clock::now();
            auto result=operation(input,workers,std::stod(argv[3]),argv[4]);
            result.compact=compact_output(input,result);
            result.operation=ns(started,Clock::now());
            if (result.after_output) result.after_output(result);
            result.after_output={};
            emit(input,result,"z3","4.16.0",argv[4],workers,n);
        }
    } catch (const std::exception& e) { std::cerr << e.what() << '\n'; return 1; }
}
