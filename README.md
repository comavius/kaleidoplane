# kaleidoplane

## Web operator

Linux では `kaleido_operator_web::WebOperator::new(&device, [width, height], initial_url)`
で Web ページをグラフに追加できます。初期 URL を省略すると `about:blank` を開きます。
出力は指定サイズの RGBA8 2D テクスチャです。

Studio で表示するには、Wayland または X11 と Vulkan が利用できる環境で実行します。

```sh
nix develop .#web --command cargo run -p kaleidoplane --features web -- --web 800x540 'https://example.com/'
```

Servo は専用スレッドの OpenGL コンテキストで WebGL / WebGL 2 を含むページを描画します。
RGBA を CPU に読み戻し、出力テクスチャへのコピーを Kaleido のグラフとまとめて submit します。

Web ノード右上の `Edit` を押すと、ブラウザの操作ウィンドウが開きます。
戻る・進む・再読み込みや URL の入力に加え、ページ内のクリック、スクロール、
キーボード入力ができます。操作したページはグラフの出力にも反映されます。
