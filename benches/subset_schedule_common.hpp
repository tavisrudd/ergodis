// Typed input is prepared from frozen JSON before the operation clock starts.
#pragma once
#include <chrono>
#include <cstdint>
#include <functional>
#include <limits>
#include <memory>
#include <fstream>
#include <iostream>
#include <sstream>
#include <stdexcept>
#include <string>
#include <vector>
#include <sys/resource.h>

using Clock = std::chrono::steady_clock;
static long long ns(Clock::time_point a, Clock::time_point b) {
    return std::chrono::duration_cast<std::chrono::nanoseconds>(b-a).count();
}
struct Instance {
    std::string row, kind;
    int target = 0;
    std::vector<int> weights, capacities;
    std::vector<std::vector<std::vector<int>>> families;
};
// Format: row kind; subset: target count weights; scheduler: resource count,
// capacities, demand count, then each option count and its load vectors.
static Instance read_instance(const char* path) {
    std::ifstream in(path);
    Instance i;
    in >> i.row >> i.kind;
    unsigned count;
    if (i.kind == "subset_sum") {
        in >> i.target >> count;
        i.weights.resize(count);
        for (auto& w : i.weights) in >> w;
    } else if (i.kind == "scheduler") {
        in >> count;
        i.capacities.resize(count);
        for (auto& c : i.capacities) in >> c;
        in >> count;
        i.families.resize(count);
        for (auto& family : i.families) {
            in >> count;
            family.resize(count, std::vector<int>(i.capacities.size()));
            for (auto& option : family) for (auto& load : option) in >> load;
        }
    } else throw std::runtime_error("unsupported input kind");
    if (!in) throw std::runtime_error("truncated typed input");
    std::string trailing;
    if (in >> trailing) throw std::runtime_error("trailing input");
    return i;
}
struct Decision {
    int32_t target;
    uint32_t status; // 0: unsat, 1: sat, 2: unknown.
};
static_assert(sizeof(Decision) == 8 && alignof(Decision) == 4);
struct Result {
    bool exact = false, has_answer = false;
    int answer = 0, lower = 0, upper = 0;
    std::vector<std::pair<int,int>> assignment;
    long long setup = 0, construction = 0, solve = 0, extraction = 0;
    long long branches = 0, conflicts = 0;
    std::string checks = "[]", statistics, reason_unknown;
    bool unknown = false;
    long long cpu_user = 0, cpu_system = 0;
    std::string worker_search_log;
    std::vector<Decision> decisions;
    std::function<void(Result&)> after_output;
    std::string compact;
    long long operation = 0;
};
struct CpuClock {
    rusage before{};
    CpuClock() { getrusage(RUSAGE_SELF,&before); }
    void finish(Result& r) const {
        rusage after{}; getrusage(RUSAGE_SELF,&after);
        r.cpu_user = (after.ru_utime.tv_sec-before.ru_utime.tv_sec)*1000000000LL +
                     (after.ru_utime.tv_usec-before.ru_utime.tv_usec)*1000LL;
        r.cpu_system = (after.ru_stime.tv_sec-before.ru_stime.tv_sec)*1000000000LL +
                       (after.ru_stime.tv_usec-before.ru_stime.tv_usec)*1000LL;
    }
};
static void check(const Instance& i, const Result& r) {
    if (!r.has_answer || (i.kind == "subset_sum" && r.answer == 0)) return;
    std::vector<bool> seen(i.kind == "subset_sum" ? i.weights.size() : i.families.size());
    std::vector<int> loads(i.capacities.size());
    long long total = 0;
    for (auto [d,o] : r.assignment) {
        if (d < 0 || static_cast<size_t>(d) >= seen.size() || seen[d])
            throw std::runtime_error("duplicate or invalid witness index");
        seen[d] = true;
        if (i.kind == "subset_sum") total += i.weights[d];
        else {
            if (o < 0 || static_cast<size_t>(o) >= i.families[d].size()) throw std::runtime_error("invalid option");
            for (size_t c=0;c<loads.size();++c) loads[c] += i.families[d][o][c];
        }
    }
    if (i.kind == "subset_sum") {
        if (total != i.target) throw std::runtime_error("subset sum mismatch");
    } else {
        if (static_cast<int>(r.assignment.size()) != r.answer) throw std::runtime_error("cardinality mismatch");
        for (size_t c=0;c<loads.size();++c) if (loads[c] > i.capacities[c]) throw std::runtime_error("capacity exceeded");
    }
}
static void json_string(std::ostream& out, const std::string& value) {
    const char* hex = "0123456789abcdef";
    out << '"';
    for (unsigned char c : value) {
        if (c == '"' || c == '\\') out << '\\' << c;
        else if (c < 32) out << "\\u00" << hex[c >> 4] << hex[c & 15];
        else out << c;
    }
    out << '"';
}
// A complete typed answer and original-index witness in bounded binary form.
// Statistics, timing samples and explanatory text are presentation metadata.
static void compact_to(std::ostream& out, const Instance& i, const Result& r) {
    if (r.assignment.size() > 4194304 || r.decisions.size() > 32)
        throw std::runtime_error("compact answer capacity");
    const auto word = [&](uint32_t v) {
        char b[4];
        for (unsigned k=0;k<4;++k) b[k]=static_cast<char>(v>>(8*k));
        out.write(b,4);
    };
    word(1); word(i.kind == "subset_sum" ? 0 : 1);
    word(unsigned(r.exact) | (unsigned(r.has_answer)<<1) | (unsigned(r.unknown)<<2));
    word(static_cast<uint32_t>(r.has_answer ? r.answer : 0));
    word(static_cast<uint32_t>(r.lower)); word(static_cast<uint32_t>(r.upper));
    word(static_cast<uint32_t>(r.assignment.size())); word(static_cast<uint32_t>(r.decisions.size()));
    for (auto [d,o] : r.assignment) { word(static_cast<uint32_t>(d)); word(static_cast<uint32_t>(o)); }
    for (auto d : r.decisions) { word(static_cast<uint32_t>(d.target)); word(d.status); }
    out.flush();
    if (!out) throw std::runtime_error("compact answer output failed");
}
static std::string compact_output(const Instance& i, const Result& r) {
    std::ostringstream out(std::ios::out | std::ios::binary);
    compact_to(out,i,r);
    return out.str();
}

static void emit(const Instance& i, const Result& r, const char* solver, const char* version,
                 const std::string& encoding, int workers, int repetition) {
    auto a = Clock::now();
    check(i,r);
    auto b = Clock::now();
    std::ostringstream out;
    out << "{\"row\":\"" << i.row << "\",\"solver\":\"" << solver
        << "\",\"version\":\"" << version << "\",\"encoding\":\"" << encoding
        << "\",\"workers\":" << workers << ",\"repetition\":" << repetition
        << ",\"status\":\"" << (r.exact ? "ok" : "bounded") << "\",\"answer\":";
    if (r.has_answer) out << r.answer; else out << "null";
    out << ",\"objective_lower_bound\":" << r.lower << ",\"objective_upper_bound\":" << r.upper
        << ",\"assignment\":[";
    bool first = true;
    for (auto [d,o] : r.assignment) {
        if (!first) out << ',';
        first = false;
        if (i.kind == "subset_sum") out << d;
        else out << "{\"demand\":" << d << ",\"option\":" << o << '}';
    }
    rusage usage{}; getrusage(RUSAGE_SELF, &usage);
    out << "],\"checks\":";
    if (r.decisions.empty()) out << r.checks;
    else {
        out << '[';
        for (size_t n=0;n<r.decisions.size();++n) {
            const auto decision=r.decisions[n];
            if (n) out << ',';
            out << "{\"target\":" << decision.target << ",\"status\":\"" << (decision.status == 0 ? "unsat" : decision.status == 1 ? "sat" : "unknown") << '\"';
            if (decision.status == 2) { out << ",\"reason\":"; json_string(out,r.reason_unknown); }
            out << '}';
        }
        out << ']';
    }
    if (!r.statistics.empty()) {
        out << ",\"statistics\":"; json_string(out,r.statistics);
        if (r.unknown) { out << ",\"reason_unknown\":"; json_string(out,r.reason_unknown); }
    } else out << ",\"branches\":" << r.branches << ",\"conflicts\":" << r.conflicts;
    if (!r.worker_search_log.empty()) { out << ",\"worker_search_log\":"; json_string(out,r.worker_search_log); }
    out << ",\"operation_cpu_user_ns\":" << r.cpu_user << ",\"operation_cpu_system_ns\":" << r.cpu_system;
    out << ",\"setup_ns\":" << r.setup << ",\"construction_ns\":" << r.construction
        << ",\"solve_ns\":" << r.solve << ",\"extraction_ns\":" << r.extraction
        << ",\"elapsed_ns\":" << r.operation
        << ",\"clock\":\"compact-output-v1\",\"result_format\":\"subset-schedule-answer.le.v1\",\"compact_bytes\":" << r.compact.size()
        << ",\"checking_ns\":" << ns(a,b) << ",\"peak_rss_kib\":" << usage.ru_maxrss;
    std::string prefix = out.str();
    auto c = Clock::now();
    // The measured serialization stage excludes this clock's own numeric suffix
    // and stdout I/O, as well as all solver and replay work.
    std::cout << prefix << ",\"serialization_ns\":" << ns(b,c) << "}" << std::endl;
}
