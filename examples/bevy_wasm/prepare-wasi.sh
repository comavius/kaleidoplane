#!/usr/bin/env bash
# Stage the upstream crates that currently treat every wasm32 target as a browser.
set -euo pipefail
cd "$(dirname "$0")"

mkdir -p target/wasi-sources
patch_dir="$PWD/target/wasi-sources"
registry="${CARGO_HOME:-$HOME/.cargo}/registry/src"

packages=(bevy_asset-0.20.1 bevy_log-0.20.1 bevy_render-0.20.1 wasdk-wgpu-0.2.0)
for package in "${packages[@]}"; do
    matches=("$registry"/*/"$package")
    if [[ ! -d "${matches[0]}" ]]; then
        cargo fetch
        break
    fi
done

for package in "${packages[@]}"; do
    matches=("$registry"/*/"$package")
    if [[ ! -d "${matches[0]}" ]]; then
        echo "Cannot find $package in $registry" >&2
        exit 1
    fi
    if [[ ! -d "$patch_dir/$package" ]]; then
        cp -R "${matches[0]}" "$patch_dir/$package"
    fi
done

for package in bevy_asset-0.20.1 bevy_log-0.20.1 bevy_render-0.20.1; do
    sed -i '/target.*dependencies\.bevy_\(app\|platform\|reflect\)/s/cfg(target_arch = "wasm32")/cfg(all(target_arch = "wasm32", target_os = "unknown"))/' "$patch_dir/$package/Cargo.toml"
done

asset_source="$patch_dir/bevy_asset-0.20.1/src/io/source.rs"
if ! grep -q 'MemoryAssetReader::default()' "$asset_source"; then
    perl -0pi -e 's@#\[cfg\(target_arch = "wasm32"\)\]\n            return Box::new\(super::wasm::HttpWasmAssetReader@#[cfg(target_os = "wasi")]\n            return Box::new(super::memory::MemoryAssetReader::default());\n            #[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]\n            return Box::new(super::wasm::HttpWasmAssetReader@' "$asset_source"
fi

screenshot="$patch_dir/bevy_render-0.20.1/src/view/window/screenshot.rs"
sed -i 's/#\[cfg(not(target_arch = "wasm32"))\]/#[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]/; s/#\[cfg(target_arch = "wasm32")\]/#[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]/' "$screenshot"

# The guest uses an offscreen texture, so omit the window-facing backend.
backend="$patch_dir/wasdk-wgpu-0.2.0/src"
sed -i '/use crate::surface::WasdkSurface;/d; s/, surface:/, _surface:/; s/surface.as_custom::<WasdkSurface>().is_some()/false/' "$backend/adapter.rs"
sed -i '/use crate::surface::WasdkSurfaceOutputDetail;/d; s/WasdkSurfaceOutputDetail::of_dispatch(detail).present();/let _ = detail; wasi_gap("offscreen WASI present");/' "$backend/queue.rs"
sed -i '/^mod surface;/d; /^pub use surface::/d' "$backend/lib.rs"
sed -i '/^use crate::surface::/d' "$backend/instance.rs"
perl -0pi -e 's@    /// A surface on the view .*?    unsafe fn create_surface@    unsafe fn create_surface@s; s@        let wgpu::SurfaceTargetUnsafe::RawHandle \{.*?Ok\(DispatchSurface::custom\(surface\)\)@        let _ = target;\n        wasi_gap("offscreen WASI surface")@s; s@    /// The format the host draws.*?    \}\n@@s' "$backend/instance.rs"
sed -i '/^    "webgpu",$/d' "$patch_dir/wasdk-wgpu-0.2.0/Cargo.toml"
sed -i '/^    #\[cfg(target_arch = "wasm32")\]$/{N;/\n    fn as_uint8array/{N;N;d;};}' "$patch_dir/wasdk-wgpu-0.2.0/src/buffer.rs"
perl -0pi -e 's/^    #\[cfg\(target_arch = "wasm32"\)\]\n    fn copy_external_image_to_texture\(.*?^    \}\n\n//ms' "$patch_dir/wasdk-wgpu-0.2.0/src/queue.rs"

cat > target/wasi-patches.toml <<EOF_CONFIG
[patch.crates-io]
bevy_asset = { path = "$patch_dir/bevy_asset-0.20.1" }
bevy_log = { path = "$patch_dir/bevy_log-0.20.1" }
bevy_render = { path = "$patch_dir/bevy_render-0.20.1" }
wasdk-wgpu = { path = "$patch_dir/wasdk-wgpu-0.2.0" }
EOF_CONFIG
