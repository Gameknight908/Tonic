/*
 * A small arm64 Android-style program that draws: the graphics calls the
 * engine makes, in the order it makes them, with no shaders. It finds Vulkan
 * with dlopen/dlsym, asks for an Android surface on an ANativeWindow, and
 * clears the swapchain to a changing colour. Our code, not Roblox's.
 *
 * Returns the number of frames presented, or minus the step that failed.
 */
#define VK_NO_PROTOTYPES
#define VK_USE_PLATFORM_ANDROID_KHR
#include <stddef.h>
#include <stdint.h>
#include <vulkan/vulkan_core.h>

struct ANativeWindow;
#include <vulkan/vulkan_android.h>

void *dlopen(const char *, int);
void *dlsym(void *, const char *);

/* The compiler may call these for struct setup even with no libc. */
void *memset(void *d, int c, size_t n) {
    volatile unsigned char *p = d;
    while (n--) *p++ = (unsigned char)c;
    return d;
}
void *memcpy(void *d, const void *s, size_t n) {
    volatile unsigned char *p = d;
    const unsigned char *q = s;
    while (n--) *p++ = *q++;
    return d;
}

static int same(const char *a, const char *b) {
    while (*a && *a == *b) a++, b++;
    return *a == *b;
}

struct report {
    char device[256];
    uint32_t device_type;
    uint32_t width, height;
    int32_t result; /* the last VkResult */
};

static PFN_vkGetInstanceProcAddr gipa;

#define LOAD(instance, name)                                                   \
    PFN_##name name = (PFN_##name)gipa(instance, #name);                       \
    if (!name) return -100 - __LINE__
#define CHECK(call, step)                                                      \
    do {                                                                       \
        VkResult r_ = (call);                                                  \
        if (r_ != VK_SUCCESS && r_ != VK_SUBOPTIMAL_KHR) {                     \
            out->result = r_;                                                  \
            return -(step);                                                    \
        }                                                                      \
    } while (0)

/* 0 to 1 and back over `period` frames. */
static float wave(int i, int period) {
    int p = i % period, half = period / 2;
    return (float)(p < half ? p : period - p) / (float)half;
}

int gfx_main(struct ANativeWindow *window, int frames, struct report *out) {
    void *lib = dlopen("libvulkan.so", 2);
    if (!lib) return -1;
    gipa = (PFN_vkGetInstanceProcAddr)dlsym(lib, "vkGetInstanceProcAddr");
    if (!gipa) return -2;

    LOAD(NULL, vkEnumerateInstanceExtensionProperties);
    VkExtensionProperties ext[64];
    uint32_t n = 64;
    VkResult r = vkEnumerateInstanceExtensionProperties(NULL, &n, ext);
    if (r != VK_SUCCESS && r != VK_INCOMPLETE) return -3;
    int android = 0;
    for (uint32_t i = 0; i < n; i++)
        android |= same(ext[i].extensionName, VK_KHR_ANDROID_SURFACE_EXTENSION_NAME);
    if (!android) return -4;

    LOAD(NULL, vkCreateInstance);
    const char *iext[] = {VK_KHR_SURFACE_EXTENSION_NAME,
                          VK_KHR_ANDROID_SURFACE_EXTENSION_NAME};
    VkApplicationInfo app = {VK_STRUCTURE_TYPE_APPLICATION_INFO};
    app.apiVersion = VK_API_VERSION_1_1;
    VkInstanceCreateInfo ici = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
    ici.pApplicationInfo = &app;
    ici.enabledExtensionCount = 2;
    ici.ppEnabledExtensionNames = iext;
    VkInstance instance;
    CHECK(vkCreateInstance(&ici, NULL, &instance), 5);

    LOAD(instance, vkCreateAndroidSurfaceKHR);
    VkAndroidSurfaceCreateInfoKHR sci = {
        VK_STRUCTURE_TYPE_ANDROID_SURFACE_CREATE_INFO_KHR};
    sci.window = window;
    VkSurfaceKHR surface;
    CHECK(vkCreateAndroidSurfaceKHR(instance, &sci, NULL, &surface), 6);

    LOAD(instance, vkEnumeratePhysicalDevices);
    LOAD(instance, vkGetPhysicalDeviceProperties);
    LOAD(instance, vkGetPhysicalDeviceQueueFamilyProperties);
    LOAD(instance, vkGetPhysicalDeviceSurfaceSupportKHR);
    LOAD(instance, vkGetPhysicalDeviceSurfaceCapabilitiesKHR);
    LOAD(instance, vkGetPhysicalDeviceSurfaceFormatsKHR);
    VkPhysicalDevice devices[8];
    uint32_t ndev = 8;
    r = vkEnumeratePhysicalDevices(instance, &ndev, devices);
    if ((r != VK_SUCCESS && r != VK_INCOMPLETE) || !ndev) return -7;

    /* A device that can draw and present; a discrete GPU if there is one. */
    VkPhysicalDevice gpu = NULL;
    uint32_t family = 0;
    for (uint32_t d = 0; d < ndev; d++) {
        VkQueueFamilyProperties q[16];
        uint32_t nq = 16;
        vkGetPhysicalDeviceQueueFamilyProperties(devices[d], &nq, q);
        for (uint32_t i = 0; i < nq; i++) {
            VkBool32 present = 0;
            vkGetPhysicalDeviceSurfaceSupportKHR(devices[d], i, surface, &present);
            if (!present || !(q[i].queueFlags & VK_QUEUE_GRAPHICS_BIT)) continue;
            VkPhysicalDeviceProperties p;
            vkGetPhysicalDeviceProperties(devices[d], &p);
            if (!gpu || p.deviceType == VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU) {
                gpu = devices[d];
                family = i;
                out->device_type = p.deviceType;
                memcpy(out->device, p.deviceName, sizeof out->device);
            }
            break;
        }
    }
    if (!gpu) return -8;

    LOAD(instance, vkCreateDevice);
    float priority = 1.0f;
    VkDeviceQueueCreateInfo qci = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO};
    qci.queueFamilyIndex = family;
    qci.queueCount = 1;
    qci.pQueuePriorities = &priority;
    const char *dext[] = {VK_KHR_SWAPCHAIN_EXTENSION_NAME};
    VkDeviceCreateInfo dci = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO};
    dci.queueCreateInfoCount = 1;
    dci.pQueueCreateInfos = &qci;
    dci.enabledExtensionCount = 1;
    dci.ppEnabledExtensionNames = dext;
    VkDevice device;
    CHECK(vkCreateDevice(gpu, &dci, NULL, &device), 9);

    LOAD(instance, vkGetDeviceProcAddr);
#define DEVICE(name)                                                           \
    PFN_##name name = (PFN_##name)vkGetDeviceProcAddr(device, #name);          \
    if (!name) return -100 - __LINE__
    DEVICE(vkGetDeviceQueue);
    DEVICE(vkCreateSwapchainKHR);
    DEVICE(vkGetSwapchainImagesKHR);
    DEVICE(vkCreateCommandPool);
    DEVICE(vkAllocateCommandBuffers);
    DEVICE(vkResetCommandBuffer);
    DEVICE(vkBeginCommandBuffer);
    DEVICE(vkCmdPipelineBarrier);
    DEVICE(vkCmdClearColorImage);
    DEVICE(vkEndCommandBuffer);
    DEVICE(vkCreateFence);
    DEVICE(vkWaitForFences);
    DEVICE(vkResetFences);
    DEVICE(vkQueueSubmit);
    DEVICE(vkQueuePresentKHR);
    DEVICE(vkQueueWaitIdle);
    DEVICE(vkAcquireNextImageKHR);
    DEVICE(vkDeviceWaitIdle);
    DEVICE(vkDestroyDevice);

    VkQueue queue;
    vkGetDeviceQueue(device, family, 0, &queue);

    VkSurfaceCapabilitiesKHR caps;
    CHECK(vkGetPhysicalDeviceSurfaceCapabilitiesKHR(gpu, surface, &caps), 10);
    VkSurfaceFormatKHR formats[64];
    uint32_t nf = 64;
    r = vkGetPhysicalDeviceSurfaceFormatsKHR(gpu, surface, &nf, formats);
    if ((r != VK_SUCCESS && r != VK_INCOMPLETE) || !nf) return -11;
    VkExtent2D extent = caps.currentExtent;
    if (extent.width == 0xffffffffu) extent.width = 1280, extent.height = 720;
    if (!(caps.supportedUsageFlags & VK_IMAGE_USAGE_TRANSFER_DST_BIT)) return -12;
    out->width = extent.width;
    out->height = extent.height;

    VkSwapchainCreateInfoKHR wci = {
        VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR};
    wci.surface = surface;
    wci.minImageCount = caps.minImageCount + 1;
    if (caps.maxImageCount && wci.minImageCount > caps.maxImageCount)
        wci.minImageCount = caps.maxImageCount;
    wci.imageFormat = formats[0].format;
    wci.imageColorSpace = formats[0].colorSpace;
    wci.imageExtent = extent;
    wci.imageArrayLayers = 1;
    wci.imageUsage =
        VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    wci.preTransform = caps.currentTransform;
    wci.compositeAlpha = (caps.supportedCompositeAlpha & VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR)
                             ? VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR
                             : VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR;
    wci.presentMode = VK_PRESENT_MODE_FIFO_KHR;
    wci.clipped = 1;
    VkSwapchainKHR swapchain;
    CHECK(vkCreateSwapchainKHR(device, &wci, NULL, &swapchain), 13);
    VkImage images[8];
    uint32_t ni = 8;
    CHECK(vkGetSwapchainImagesKHR(device, swapchain, &ni, images), 14);

    VkCommandPoolCreateInfo pci = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
    pci.flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT;
    pci.queueFamilyIndex = family;
    VkCommandPool pool;
    CHECK(vkCreateCommandPool(device, &pci, NULL, &pool), 15);
    VkCommandBufferAllocateInfo ai = {
        VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
    ai.commandPool = pool;
    ai.commandBufferCount = 1;
    VkCommandBuffer cmd;
    CHECK(vkAllocateCommandBuffers(device, &ai, &cmd), 16);
    VkFenceCreateInfo fci = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    VkFence acquired;
    CHECK(vkCreateFence(device, &fci, NULL, &acquired), 17);

    int shown = 0;
    for (int i = 0; i < frames; i++) {
        uint32_t index = 0;
        r = vkAcquireNextImageKHR(device, swapchain, UINT64_MAX, VK_NULL_HANDLE,
                                  acquired, &index);
        /* The window was closed or resized: stop, having drawn what we did. */
        if (r != VK_SUCCESS && r != VK_SUBOPTIMAL_KHR) break;
        CHECK(vkWaitForFences(device, 1, &acquired, 1, UINT64_MAX), 18);
        CHECK(vkResetFences(device, 1, &acquired), 19);

        vkResetCommandBuffer(cmd, 0);
        VkCommandBufferBeginInfo bi = {
            VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
        CHECK(vkBeginCommandBuffer(cmd, &bi), 20);
        VkImageSubresourceRange range = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
        VkImageMemoryBarrier b = {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER};
        b.oldLayout = VK_IMAGE_LAYOUT_UNDEFINED;
        b.newLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
        b.dstAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
        b.srcQueueFamilyIndex = b.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
        b.image = images[index];
        b.subresourceRange = range;
        vkCmdPipelineBarrier(cmd, VK_PIPELINE_STAGE_TRANSFER_BIT,
                             VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 0, NULL, 0, NULL, 1, &b);
        VkClearColorValue color;
        color.float32[0] = wave(i, 240);
        color.float32[1] = wave(i + 80, 240);
        color.float32[2] = wave(i + 160, 240);
        color.float32[3] = 1.0f;
        vkCmdClearColorImage(cmd, images[index],
                             VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, &color, 1, &range);
        b.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
        b.newLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
        b.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
        b.dstAccessMask = 0;
        vkCmdPipelineBarrier(cmd, VK_PIPELINE_STAGE_TRANSFER_BIT,
                             VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, 0, 0, NULL, 0, NULL,
                             1, &b);
        CHECK(vkEndCommandBuffer(cmd), 21);
        VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO};
        si.commandBufferCount = 1;
        si.pCommandBuffers = &cmd;
        CHECK(vkQueueSubmit(queue, 1, &si, VK_NULL_HANDLE), 22);
        CHECK(vkQueueWaitIdle(queue), 23);
        VkPresentInfoKHR pi = {VK_STRUCTURE_TYPE_PRESENT_INFO_KHR};
        pi.swapchainCount = 1;
        pi.pSwapchains = &swapchain;
        pi.pImageIndices = &index;
        r = vkQueuePresentKHR(queue, &pi);
        if (r != VK_SUCCESS && r != VK_SUBOPTIMAL_KHR) break;
        shown++;
    }
    vkDeviceWaitIdle(device);
    vkDestroyDevice(device, NULL);
    return shown;
}
