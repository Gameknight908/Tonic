#pragma once

// Built shaders, kept on disk for the next launch. Off unless FIZZ_CACHE_DIR
// names a folder. Every failure here just means the effect is built again.

#include <algorithm>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <string>
#include <type_traits>
#include <vector>

#include "effects/compiler/compile_cache.hh"
#include "vendor/reshade/effect_module.hh"

// Changes when the shader compiler does (set by the Windows build).
#ifndef FIZZ_COMPILER_STAMP
#define FIZZ_COMPILER_STAMP "unstamped"
#endif

namespace VKIntox::diskCache
{
    namespace detail
    {
        constexpr uint32_t formatVersion = 1;

        struct Writer
        {
            static constexpr bool reading = false;
            std::string           out;
            void                  raw(void* p, size_t n)
            {
                out.append(static_cast<const char*>(p), n);
            }
        };

        struct Reader
        {
            static constexpr bool reading = true;
            const char*           at;
            const char*           end;
            bool                  ok = true;
            void                  raw(void* p, size_t n)
            {
                if (!ok || static_cast<size_t>(end - at) < n)
                {
                    ok = false;
                    std::memset(p, 0, n);
                    return;
                }
                std::memcpy(p, at, n);
                at += n;
            }
        };

        // declared before any is defined: each calls others
        template <class A, class T, std::enable_if_t<std::is_arithmetic_v<T> || std::is_enum_v<T>, int> = 0>
        void io(A& a, T& v);
        template <class A>
        void io(A& a, bool& v);
        template <class A>
        void io(A& a, std::string& v);
        template <class A, class T>
        void io(A& a, std::vector<T>& v);
        template <class A, class T, size_t N>
        void io(A& a, T (&v)[N]);
        template <class A>
        void io(A& a, reshadefx::type& v);
        template <class A>
        void io(A& a, reshadefx::constant& v);
        template <class A>
        void io(A& a, reshadefx::annotation& v);
        template <class A>
        void io(A& a, reshadefx::texture_info& v);
        template <class A>
        void io(A& a, reshadefx::sampler_info& v);
        template <class A>
        void io(A& a, reshadefx::uniform_info& v);
        template <class A>
        void io(A& a, reshadefx::entry_point& v);
        template <class A>
        void io(A& a, reshadefx::pass_info& v);
        template <class A>
        void io(A& a, reshadefx::technique_info& v);
        template <class A>
        void io(A& a, reshadefx::module& v);

        template <class A, class... T>
        void all(A& a, T&... v)
        {
            (io(a, v), ...);
        }

        template <class A, class T, std::enable_if_t<std::is_arithmetic_v<T> || std::is_enum_v<T>, int>>
        void io(A& a, T& v)
        {
            a.raw(&v, sizeof(v));
        }

        template <class A>
        void io(A& a, bool& v)
        {
            uint8_t byte = v ? 1 : 0;
            a.raw(&byte, 1);
            v = byte != 0;
        }

        // the length of a list; no element takes less than a byte
        template <class A, class C>
        bool length(A& a, C& c)
        {
            uint64_t n = c.size();
            a.raw(&n, sizeof(n));
            if constexpr (A::reading)
            {
                if (!a.ok || n > static_cast<uint64_t>(a.end - a.at))
                {
                    a.ok = false;
                    return false;
                }
                c.resize(static_cast<size_t>(n));
            }
            return true;
        }

        template <class A>
        void io(A& a, std::string& v)
        {
            if (length(a, v) && !v.empty())
                a.raw(v.data(), v.size());
        }

        template <class A, class T>
        void io(A& a, std::vector<T>& v)
        {
            if (length(a, v))
                for (T& element : v)
                    io(a, element);
        }

        template <class A, class T, size_t N>
        void io(A& a, T (&v)[N])
        {
            for (T& element : v)
                io(a, element);
        }

        // Each struct is taken apart by name and count, so that a field added by
        // a newer ReShade stops the build here instead of being left out.

        template <class A>
        void io(A& a, reshadefx::type& v)
        {
            auto& [base, rows, cols, qualifiers, array_length, definition] = v;
            all(a, base, rows, cols, qualifiers, array_length, definition);
        }

        template <class A>
        void io(A& a, reshadefx::constant& v)
        {
            static_assert(sizeof(reshadefx::constant) == sizeof(v.as_uint) + sizeof(v.string_data) + sizeof(v.array_data),
                          "reshadefx::constant has a field this cache does not keep");
            io(a, v.as_uint);
            io(a, v.string_data);
            io(a, v.array_data);
        }

        template <class A>
        void io(A& a, reshadefx::annotation& v)
        {
            auto& [type, name, value] = v;
            all(a, type, name, value);
        }

        template <class A>
        void io(A& a, reshadefx::texture_info& v)
        {
            auto& [id, binding, semantic, unique_name, annotations, width, height, depth, levels, dimensions, format] = v;
            all(a, id, binding, semantic, unique_name, annotations, width, height, depth, levels, dimensions, format);
        }

        template <class A>
        void io(A& a, reshadefx::sampler_info& v)
        {
            auto& [id, binding, texture_binding, unique_name, texture_name, annotations, dimensions, filter, address_u,
                   address_v, address_w, min_lod, max_lod, lod_bias, srgb, storage] = v;
            all(a, id, binding, texture_binding, unique_name, texture_name, annotations, dimensions, filter, address_u,
                address_v, address_w, min_lod, max_lod, lod_bias, srgb, storage);
        }

        template <class A>
        void io(A& a, reshadefx::uniform_info& v)
        {
            auto& [name, type, size, offset, annotations, has_initializer_value, initializer_value] = v;
            all(a, name, type, size, offset, annotations, has_initializer_value, initializer_value);
        }

        template <class A>
        void io(A& a, reshadefx::entry_point& v)
        {
            auto& [name, stage, local_size_x, local_size_y, local_size_z] = v;
            all(a, name, stage, local_size_x, local_size_y, local_size_z);
        }

        template <class A>
        void io(A& a, reshadefx::pass_info& v)
        {
            auto& [render_target_names, vs_entry_point, ps_entry_point, cs_entry_point, compute_group_size_x,
                   compute_group_size_y, compute_group_size_z, dispatch_size_x, dispatch_size_y, dispatch_size_z,
                   clear_render_targets, srgb_write_enable, blend_enable, stencil_enable, color_write_mask,
                   stencil_read_mask, stencil_write_mask, blend_op, blend_op_alpha, src_blend, dest_blend,
                   src_blend_alpha, dest_blend_alpha, stencil_comparison_func, stencil_reference_value, stencil_op_pass,
                   stencil_op_fail, stencil_op_depth_fail, num_vertices, topology, viewport_width, viewport_height] = v;
            all(a, render_target_names, vs_entry_point, ps_entry_point, cs_entry_point, compute_group_size_x,
                compute_group_size_y, compute_group_size_z, dispatch_size_x, dispatch_size_y, dispatch_size_z,
                clear_render_targets, srgb_write_enable, blend_enable, stencil_enable, color_write_mask,
                stencil_read_mask, stencil_write_mask, blend_op, blend_op_alpha, src_blend, dest_blend, src_blend_alpha,
                dest_blend_alpha, stencil_comparison_func, stencil_reference_value, stencil_op_pass, stencil_op_fail,
                stencil_op_depth_fail, num_vertices, topology, viewport_width, viewport_height);
        }

        template <class A>
        void io(A& a, reshadefx::technique_info& v)
        {
            auto& [name, passes, annotations] = v;
            all(a, name, passes, annotations);
        }

        template <class A>
        void io(A& a, reshadefx::module& v)
        {
            auto& [hlsl, spirv, entry_points, textures, samplers, uniforms, spec_constants, techniques,
                   total_uniform_size, num_sampler_bindings, num_texture_bindings] = v;
            all(a, hlsl, spirv, entry_points, textures, samplers, uniforms, spec_constants, techniques,
                total_uniform_size, num_sampler_bindings, num_texture_bindings);
        }
    } // namespace detail

    inline std::filesystem::path folder()
    {
#ifdef _WIN32
        const wchar_t* dir = _wgetenv(L"FIZZ_CACHE_DIR");
#else
        const char* dir = std::getenv("FIZZ_CACHE_DIR");
#endif
        return dir && *dir ? std::filesystem::path(dir) : std::filesystem::path();
    }

    // Reads a file written by `write`; one that is damaged is removed.
    inline bool read(const std::string& name, std::string& payload)
    {
        const std::filesystem::path dir = folder();
        if (dir.empty())
            return false;
        std::ifstream file(dir / name, std::ios::binary);
        if (!file)
            return false;
        const std::string all((std::istreambuf_iterator<char>(file)), std::istreambuf_iterator<char>());
        file.close();
        constexpr size_t header = 4 + sizeof(uint64_t);
        uint64_t         sum    = 0;
        if (all.size() > header && all.compare(0, 4, "FIZZ") == 0)
        {
            std::memcpy(&sum, all.data() + 4, sizeof(sum));
            if (sum == hashBytes(all.data() + header, all.size() - header))
            {
                payload = all.substr(header);
                return true;
            }
        }
        std::error_code ec;
        std::filesystem::remove(dir / name, ec);
        return false;
    }

    // Whole or not at all: written beside the file, then renamed over it, since
    // two copies of the game may be running.
    inline void write(const std::string& name, const std::string& payload)
    {
        const std::filesystem::path dir = folder();
        if (dir.empty())
            return;
        std::error_code ec;
        std::filesystem::create_directories(dir, ec);
        const auto unique = std::chrono::steady_clock::now().time_since_epoch().count();
        const auto part   = dir / (name + "." + std::to_string(unique) + ".tmp");
        {
            std::ofstream  file(part, std::ios::binary | std::ios::trunc);
            const uint64_t sum = hashBytes(payload.data(), payload.size());
            file.write("FIZZ", 4);
            file.write(reinterpret_cast<const char*>(&sum), sizeof(sum));
            file.write(payload.data(), static_cast<std::streamsize>(payload.size()));
            if (!file.flush())
            {
                file.close();
                std::filesystem::remove(part, ec);
                return;
            }
        }
        std::filesystem::rename(part, dir / name, ec);
        if (ec)
            std::filesystem::remove(part, ec);
    }

    // Every window size builds its own, so the oldest go once there are many.
    inline void prune(size_t most = 400, size_t keep = 300)
    {
        const std::filesystem::path dir = folder();
        if (dir.empty())
            return;
        std::error_code                                                                    ec;
        std::vector<std::pair<std::filesystem::file_time_type, std::filesystem::path>> found;
        for (std::filesystem::directory_iterator it(dir, ec), end; !ec && it != end; it.increment(ec))
        {
            std::error_code one;
            const auto      when = it->last_write_time(one);
            if (!one && it->path().filename().string().rfind("fx-", 0) == 0)
                found.emplace_back(when, it->path());
        }
        if (found.size() <= most)
            return;
        std::sort(found.begin(), found.end());
        for (size_t i = 0; i + keep < found.size(); ++i)
            std::filesystem::remove(found[i].second, ec);
    }

    // `source` is the preprocessor's output, with every include, macro and the
    // window size folded in; `flags` are the code generator's options.
    inline std::string moduleName(const std::string& source, uint32_t flags)
    {
        const std::string build = std::string(FIZZ_COMPILER_STAMP) + "/" + std::to_string(detail::formatVersion) + "/"
                                  + std::to_string(sizeof(reshadefx::module)) + "/"
                                  + std::to_string(sizeof(reshadefx::pass_info));
        char name[64];
        std::snprintf(name, sizeof(name), "fx-%016llx-%x-%016llx.bin",
                      static_cast<unsigned long long>(hashBytes(source.data(), source.size())), flags,
                      static_cast<unsigned long long>(hashBytes(build.data(), build.size())));
        return name;
    }

    inline bool loadModule(const std::string& name, reshadefx::module& module)
    {
        std::string payload;
        if (!read(name, payload))
            return false;
        detail::Reader    in{payload.data(), payload.data() + payload.size()};
        reshadefx::module loaded;
        detail::io(in, loaded);
        if (!in.ok || in.at != in.end)
            return false;
        module = std::move(loaded);
        return true;
    }

    inline void storeModule(const std::string& name, const reshadefx::module& module)
    {
        if (folder().empty())
            return;
        static const bool pruned = (prune(), true);
        (void) pruned;
        detail::Writer    out;
        reshadefx::module copy = module;
        detail::io(out, copy);
        write(name, out.out);
    }
} // namespace VKIntox::diskCache
