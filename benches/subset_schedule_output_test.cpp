// Functional compact-output checks require no solver library or operation clock.
#include "subset_schedule_common.hpp"
#include <cassert>

static std::string hex(const std::string& bytes) {
    const char* digits="0123456789abcdef";
    std::string out;
    for (unsigned char c : bytes) { out += digits[c>>4]; out += digits[c&15]; }
    return out;
}
struct Buffer : std::stringbuf {
    int failure;
    bool flushed=false;
    explicit Buffer(int fail): failure(fail) {}
    std::streamsize xsputn(const char* p, std::streamsize n) override {
        return failure == 1 ? 0 : std::stringbuf::xsputn(p,n);
    }
    int sync() override { flushed=true; return failure == 2 ? -1 : 0; }
};
int main() {
    Instance source; source.kind="scheduler";
    Result result; result.exact=true; result.has_answer=true;
    result.answer=result.lower=result.upper=1;
    result.assignment={{0,1}}; result.decisions={{1,1},{2,0}};
    const auto bytes=compact_output(source,result);
    assert(hex(bytes)=="0100000001000000030000000100000001000000010000000100000002000000000000000100000001000000010000000200000000000000");
    for (int fail=0;fail<=2;++fail) {
        Buffer buffer(fail); std::ostream sink(&buffer);
        bool stopped=false;
        try {
            compact_to(sink,source,result);
            assert(buffer.flushed);
            stopped=true;
        } catch (const std::runtime_error&) { assert(fail != 0); }
        assert(stopped == (fail == 0));
    }
}
