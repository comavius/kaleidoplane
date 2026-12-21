# Kaleido Wasm plugin SDK

Rust で Kaleido の Wasm operator を実装するライブラリです。プラグインのクレートを `cdylib` にして、このライブラリを依存関係に追加します。

## プラグインを作る

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
kaleido_plugin_wasm = { path = "../kaleidoplane/crates/kaleido_plugin_wasm" }
```

`src/lib.rs` で `Operator` を実装し、`export_operator!` で登録します。この例は入力ポート 0 の値を出力ポート 0 に渡します。

```rust
use kaleido_plugin_wasm::{Operator, data, export_operator};

struct PassThrough;

impl Operator for PassThrough {
    async fn evaluate() -> Result<(), String> {
        let input = data::input(0).ok_or("missing input")?;
        data::output(0, input);
        Ok(())
    }
}

export_operator!(PassThrough);
```

Rustup を使っている場合は `wasm32-wasip1` ターゲットを追加します。プラグインのクレートでビルドを実行します。

```sh
rustup target add wasm32-wasip1
cargo build --target wasm32-wasip1 --release
```

生成した `.wasm` は、ホスト側で `kaleido_operator_wasm` を使って読み込みます。ポートの型とサイズはグラフ側で宣言します。`data::input_value` と `data::output_value` で CPU の値を読み書きできます。データハンドルの有効期間は 1 回の評価です。

ホスト側の `PortSpecs` で出力を `OutputRequirement::Optional` と宣言できます。ゲストがその評価でポートに書き込まずに `Ok(())` を返すと、出力は `None` になります。CPU と GPU のどちらの出力にも適用されます。必須出力は評価が成功するたびに書き込んでください。

プラグイン ABI は `kaleido:plugin@0.4.0` です。旧 ABI の Wasm はこの SDK で再ビルドしてください。

## GPU リソースを使う

GPU 操作には `wasi:webgpu@0.3.0-rc.2` を使います。Rust では `kaleido_plugin_wasm::webgpu` で操作できます。`data::texture` と `data::buffer` は入力値を WASI WebGPU のリソースとして借り出し、`data::output_texture` と `data::output_buffer` は描画先などを GPU リソースのまま出力ポートに渡します。

ゲストの `submit` は仮想キューにコマンドを登録します。`on-submitted-work-done` は仮想キューの処理として即時に完了します。実 GPU への投入は評価に成功した後で、レンダラーがフレームの他のコマンドとまとめてグラフの依存順で処理します。GPU データの読み戻しには対応していません。`MAP_WRITE` のマッピングは CPU 側で行い、`unmap` 時にアップロードを記録します。

## Bevy のテクスチャ出力サンプルをビルドする

[Bevy サンプル](../../examples/bevy_wasm)は `wasdk-wgpu` を通じて WASI WebGPU を使います。Bevy の Render World が `Camera2d` と `Mesh2d` で浮遊する三角形を描き、出力ポート 0 に 480 × 320 の `Rgba8Unorm` テクスチャを渡します。入力ポート 0 は経過秒を受け取ります。

`wasm32-wasip1` ターゲットを用意したうえで、Kaleido のワークスペースルートから実行します。

```sh
bash examples/bevy_wasm/build.sh
```

Nix のデフォルトの開発シェルを使っている場合は、ゲストのビルドに Rustup のコンパイラーを指定します。

```sh
rustup target add --toolchain stable wasm32-wasip1 &&
  RUSTC="$(rustup which --toolchain stable rustc)" bash examples/bevy_wasm/build.sh
```

ゲストビルド時に Cargo が表示する `Adding` は、Bevy と `wasdk-wgpu` にビルド用のローカルパッチを適用した記録です。成果物は `target/bevy-wasi/wasm32-wasip1/release/bevy_wasm.wasm` に生成されます。
