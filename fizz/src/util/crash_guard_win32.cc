#include "util/crash_guard.hh"

#include <windows.h>

#include <excpt.h>

namespace VKIntox
{
    namespace
    {
        int onlyFaults(unsigned long code)
        {
            switch (code)
            {
                case EXCEPTION_ACCESS_VIOLATION:
                case EXCEPTION_INT_DIVIDE_BY_ZERO:
                case EXCEPTION_FLT_DIVIDE_BY_ZERO:
                case EXCEPTION_ILLEGAL_INSTRUCTION:
                case EXCEPTION_ARRAY_BOUNDS_EXCEEDED: return EXCEPTION_EXECUTE_HANDLER;
                default: return EXCEPTION_CONTINUE_SEARCH;
            }
        }
    } // namespace

    // Nothing with a destructor may live in the function that holds `__try`.
    bool runGuarded(const std::function<void()>& work)
    {
        __try
        {
            work();
            return true;
        }
        __except (onlyFaults(GetExceptionCode()))
        {
            return false;
        }
    }
} // namespace VKIntox
