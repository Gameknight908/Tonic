// Frame generation is not part of the Windows build: its model runs in a Linux
// program and shares images by file descriptor.

#include "framegen/engine.hh"
#include "framegen/present.hh"

namespace VKIntox::FrameGen
{
    std::string engineStatus()
    {
        return "Frame generation is not available on Windows.";
    }

    bool engineAvailable()
    {
        return false;
    }

    void releaseEngineInstance(LogicalDevice*) {}

    uint32_t sessionMultiplierCap()
    {
        return 1;
    }

    bool presentModeQueuesEveryFrame(VkPresentModeKHR)
    {
        return false;
    }

    void forceFifoInPresentChain(const VkPresentInfoKHR*) {}

    bool modifySwapchainCreateInfo(LogicalDevice*, VkSwapchainCreateInfoKHR&, const FgProfile&)
    {
        return false;
    }

    // Never made: `active` says no.
    EngineContext::~EngineContext() {}
    EngineInstance::~EngineInstance() {}
    void EngineInstance::ObjectDeleter::operator()(void*) const {}
    void EngineContext::ObjectDeleter::operator()(void*) const {}

    bool FgSwapchain::active(LogicalDevice*, const FgProfile&)
    {
        return false;
    }

    FgSwapchain::FgSwapchain(LogicalDevice*, LogicalSwapchain*, const FgProfile&) {}

    FgSwapchain::~FgSwapchain() {}

    VkResult FgSwapchain::present(LogicalDevice*, LogicalSwapchain*, uint32_t, VkQueue, VkSemaphore, VkImage,
                                  VkImageLayout, bool, bool, const VkPresentInfoKHR*)
    {
        return VK_ERROR_FEATURE_NOT_PRESENT;
    }

    bool FgSwapchain::hostLost() const
    {
        return false;
    }

    bool FgSwapchain::waitPresenterIdle(uint32_t)
    {
        return true;
    }

    bool FgSwapchain::flushPaced(uint32_t) noexcept
    {
        return true;
    }
} // namespace VKIntox::FrameGen
