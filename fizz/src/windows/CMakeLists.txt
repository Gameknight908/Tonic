# VKIntox.dll for Windows: the Vulkan layer and its menu, without frame
# generation. Built with clang-cl and Ninja; see build.ps1 beside this file.
cmake_minimum_required(VERSION 3.24)
project(vkintox C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded")

include(FetchContent)
FetchContent_Declare(vulkan_headers
    GIT_REPOSITORY https://github.com/KhronosGroup/Vulkan-Headers GIT_TAG vulkan-sdk-1.4.309.0 GIT_SHALLOW TRUE
    SOURCE_SUBDIR none)
FetchContent_Declare(spirv_headers
    GIT_REPOSITORY https://github.com/KhronosGroup/SPIRV-Headers GIT_TAG vulkan-sdk-1.4.309.0 GIT_SHALLOW TRUE
    SOURCE_SUBDIR none)
FetchContent_MakeAvailable(vulkan_headers spirv_headers)

get_filename_component(SRC "${CMAKE_CURRENT_SOURCE_DIR}/.." ABSOLUTE)
if(NOT EXISTS "${SRC}/vendor/imgui/imgui.h" OR NOT EXISTS "${SRC}/vendor/reshade/effect_parser.hh")
    message(FATAL_ERROR "The vendored ImGui and ReShade are missing: git submodule update --init "
        "fizz/src/vendor/imgui fizz/src/vendor/reshade")
endif()

file(READ "${SRC}/../VERSION" VERSION_TEXT)
string(STRIP "${VERSION_TEXT}" VERSION_TEXT)
file(WRITE "${CMAKE_BINARY_DIR}/version.hh" "#define VKINTOX_VERSION \"${VERSION_TEXT}\"\n")

# The system-wide places of Linux, of which there are none here.
file(WRITE "${CMAKE_BINARY_DIR}/config_paths.hh"
    "#define SYSCONFDIR \"/nonexistent\"\n#define DATADIR \"/nonexistent\"\n")

file(GLOB RESHADE "${SRC}/vendor/reshade/effect_*.cc" "${SRC}/vendor/reshade/effect_*.cpp")
list(FILTER RESHADE EXCLUDE REGEX "codegen_(glsl|hlsl|dxbc|dxil)")

# Built shaders are kept on disk. They are built again when the compiler changes.
file(GLOB compiler_files ${RESHADE} "${SRC}/vendor/reshade/effect_*.hh" "${SRC}/vendor/reshade/*.inl")
set(compiler_hashes "")
foreach(file ${compiler_files})
  file(SHA256 "${file}" one)
  string(APPEND compiler_hashes ${one})
endforeach()
string(SHA256 compiler_stamp "${compiler_hashes}")
string(SUBSTRING ${compiler_stamp} 0 16 compiler_stamp)
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS ${compiler_files})

set(LAYER
    layer/vkintox.cc layer/pass_log.cc layer/hud_protection.cc depth/depth.cc depth/depth_dump.cc
    util/async_writer.cc util/logger.cc util/util.cc util/crash_guard_win32.cc
    render/resources/buffer.cc render/resources/descriptor_set.cc render/resources/format.cc
    render/resources/image.cc render/resources/image_view.cc render/resources/sampler.cc
    render/command_buffer.cc render/device/vk_handle.cc render/device/memory.cc render/device/vkdispatch.cc
    render/swapchain/fake_swapchain.cc render/swapchain/logical_swapchain.cc
    render/pipeline/framebuffer.cc render/pipeline/graphics_pipeline.cc render/pipeline/renderpass.cc
    render/pipeline/shader.cc
    config/config.cc config/config_serializer.cc config/config_serializer_profile.cc config/settings_manager.cc
    effects/runtime/effect.cc effects/runtime/effect_registry.cc effects/runtime/effect_reshade.cc
    effects/runtime/effect_transfer.cc effects/runtime/hud_preserve.cc
    effects/compiler/reshade_parser.cc effects/compiler/reshade_uniforms.cc
    input/common/input_blocker.cc input/common/keyboard_input.cc input/common/mouse_input.cc
    input/win32/input_win32.cc input/win32/surface_win32.cc
    vendor/stb/stb_image.c vendor/stb/stb_image_resize.c
    windows/framegen_stub.cc windows/get_effects.cc)

set(OVERLAY
    overlay/shell/imgui_overlay.cc overlay/shell/fps_metrics.cc overlay/shell/ui_dialog.cc
    overlay/shell/ui_menu.cc overlay/views/view_add_effects.cc overlay/views/view_advanced.cc
    overlay/views/view_configs.cc overlay/views/view_diagnostics.cc overlay/views/view_about.cc
    overlay/views/view_fg.cc overlay/views/view_settings.cc overlay/views/view_shader_manager.cc
    overlay/views/view_shader_test.cc overlay/views/view_main.cc overlay/fields/field_editor.cc
    overlay/fields/fields/field_bool.cc overlay/fields/fields/field_float.cc
    overlay/fields/fields/field_floatvec.cc overlay/fields/fields/field_int.cc
    overlay/fields/fields/field_intvec.cc overlay/fields/fields/field_uint.cc
    overlay/fields/fields/field_uintvec.cc
    vendor/imgui/imgui.cc vendor/imgui/imgui_draw.cc vendor/imgui/imgui_tables.cc
    vendor/imgui/backends/imgui_impl_vulkan.cc)

list(TRANSFORM LAYER PREPEND "${SRC}/")
list(TRANSFORM OVERLAY PREPEND "${SRC}/")

# The panel's own look. ImGui is a submodule, so copies of the two files that
# draw the widgets are patched instead of the files themselves.
find_package(Git REQUIRED)
set(WIDGETS "${CMAKE_BINARY_DIR}/widgets")
set(WIDGETS_PATCH "${CMAKE_CURRENT_SOURCE_DIR}/widgets.patch")
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${WIDGETS_PATCH}")
file(REMOVE_RECURSE "${WIDGETS}")
foreach(name imgui_m3.cc imgui_widgets.cc)
    file(COPY "${SRC}/vendor/imgui/${name}" DESTINATION "${WIDGETS}")
    list(APPEND OVERLAY "${WIDGETS}/${name}")
endforeach()
# Inside a repository git apply can skip files and still succeed: keep it from
# finding ours, and look at what it did.
execute_process(
    COMMAND "${CMAKE_COMMAND}" -E env "GIT_CEILING_DIRECTORIES=${CMAKE_BINARY_DIR}"
        "${GIT_EXECUTABLE}" apply -p2 --ignore-whitespace "${WIDGETS_PATCH}"
    WORKING_DIRECTORY "${WIDGETS}" RESULT_VARIABLE PATCH_FAILED)
foreach(name imgui_m3.cc imgui_widgets.cc)
    file(STRINGS "${WIDGETS}/${name}" MARK REGEX "// Tonic: " LIMIT_COUNT 1)
    if(PATCH_FAILED OR NOT MARK)
        message(FATAL_ERROR "widgets.patch does not apply to ${name}: was the ImGui submodule moved?")
    endif()
endforeach()

# Tonic: the menu in other languages. The words are compiled in, and a copy of
# the file that draws and measures text asks for them.
set(tables "")
set(entries "")
foreach(code es pt-BR fr de ru ja ko zh-CN)
    set(source "${CMAKE_CURRENT_SOURCE_DIR}/lang/${code}.tsv")
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${source}")
    file(READ "${source}" hex HEX)
    string(REGEX REPLACE "([0-9a-f][0-9a-f])" "0x\\1," bytes "${hex}")
    string(MAKE_C_IDENTIFIER "${code}" name)
    string(APPEND tables "static const unsigned char kFizz_${name}[] = {${bytes}0};\n")
    string(APPEND entries "    {\"${code}\", kFizz_${name}},\n")
endforeach()
file(CONFIGURE OUTPUT "${CMAKE_BINARY_DIR}/fizz_lang_tables.hh" @ONLY CONTENT
    "@tables@static const struct { const char* code; const unsigned char* text; } kFizzTables[] = {\n@entries@};\n")
list(APPEND OVERLAY "${SRC}/overlay/shell/fizz_lang.cc")

set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${SRC}/vendor/imgui/imgui_draw.cc")
file(READ "${SRC}/vendor/imgui/imgui_draw.cc" DRAW)
string(REGEX REPLACE
    "(void ImDrawList::AddText\\(ImFont\\*[^{\r\n]*const char\\* ([A-Za-z_]+), const char\\* ([A-Za-z_]+), float[^{\r\n]*[\r\n]+{)"
    "\\1\n    fizz_tr(\\2, \\3);" DRAW "${DRAW}")
# Asked where the text stopped, it is left as it is: typing into a box does that.
string(REGEX REPLACE
    "(ImVec2 ImFont::CalcTextSizeA\\([^{\r\n]*const char\\* ([A-Za-z_]+), const char\\* ([A-Za-z_]+), const char\\*\\* ([A-Za-z_]+)\\)[^{\r\n]*[\r\n]+{)"
    "\\1\n    if (!\\4) fizz_tr(\\2, \\3);" DRAW "${DRAW}")
string(REGEX MATCHALL "fizz_tr\\(" hooks "${DRAW}")
list(LENGTH hooks hooks)
if(hooks EQUAL 2)
    file(WRITE "${WIDGETS}/imgui_draw.cc" "void fizz_tr(const char*& begin, const char*& end);\n${DRAW}")
    list(REMOVE_ITEM OVERLAY "${SRC}/vendor/imgui/imgui_draw.cc")
    list(APPEND OVERLAY "${WIDGETS}/imgui_draw.cc")
else()
    message(WARNING "Fizz's menu stays in English: imgui_draw.cc is not as it was")
endif()

add_library(vkintox SHARED ${LAYER} ${OVERLAY} ${RESHADE})
target_include_directories(vkintox PRIVATE
    compat "${CMAKE_BINARY_DIR}" spv "${SRC}" "${SRC}/vendor" "${SRC}/vendor/reshade" "${SRC}/vendor/imgui"
    "${SRC}/vendor/stb" "${vulkan_headers_SOURCE_DIR}/include"
    "${spirv_headers_SOURCE_DIR}/include" "${spirv_headers_SOURCE_DIR}/include/spirv/unified1")
target_compile_definitions(vkintox PRIVATE
    IMGUI_IMPL_VULKAN_NO_PROTOTYPES NOMINMAX WIN32_LEAN_AND_MEAN _CRT_SECURE_NO_WARNINGS
    _CRT_NONSTDC_NO_WARNINGS _USE_MATH_DEFINES _WIN32_WINNT=0x0A00
    FIZZ_COMPILER_STAMP="${compiler_stamp}")
if(MSVC)
    target_compile_options(vkintox PRIVATE /EHsc /utf-8 /bigobj)
    # ReShade is C++17: its u8string() has to stay a std::string.
    set_source_files_properties(${RESHADE} PROPERTIES COMPILE_OPTIONS /Zc:char8_t-)
endif()
target_link_libraries(vkintox PRIVATE user32 shell32 gdi32)
set_target_properties(vkintox PROPERTIES OUTPUT_NAME vkintox PREFIX "")

configure_file(VKIntox.json "${CMAKE_BINARY_DIR}/VKIntox.json" COPYONLY)
