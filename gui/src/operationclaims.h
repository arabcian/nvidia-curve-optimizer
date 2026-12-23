#pragma once
// Explicitly audited privileged operations. Unclassified helpers continue to
// use their original backend locks; this is not a system-wide hardware lock.
#include <string_view>
#include <vector>
namespace operations {
enum class Resource { GpuCurve, GpuProfiles };
enum class Access { Read, Write };
struct Claim { Resource resource; Access access; };
struct RequestClaims { std::vector<Claim> claims; bool recoveryOverride=false; };
inline bool conflicts(const Claim &a,const Claim &b){return a.resource==b.resource&&(a.access==Access::Write||b.access==Access::Write);}
inline RequestClaims classify(std::string_view helper,std::string_view op){
    using R=Resource;using A=Access;
    if(helper=="nvcurve-root-helper"){
        if(op=="read_gpu_curve"||op=="read_sensors")return {{{R::GpuCurve,A::Read}},false};
        if(op=="write_nvcurve_profile"||op=="delete_nvcurve_profile"||op=="set_default_gpu_profile")return {{{R::GpuProfiles,A::Write}},false};
        if(op=="apply_named_profile"||op=="run_gpu_autoload")return {{{R::GpuCurve,A::Write},{R::GpuProfiles,A::Read}},false};
        if(op=="apply_gpu_offsets"||op=="set_powermizer"||op=="set_vram_memlock"||op=="set_gpu_clocklock")return {{{R::GpuCurve,A::Write}},false};
        if(op=="reset_gpu_curve"||op=="reset_all"||op=="reset_vram_memlock"||op=="reset_gpu_clocklock")return {{{R::GpuCurve,A::Write}},true};
    }
    return {};
}
} // namespace operations
