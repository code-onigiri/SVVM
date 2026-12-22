# SVVM プラグイン SDK

SVVM Linux 版の独自プラグイン仕様です。YMM4 のプラグインとは互換性がありません。サンプルは [`examples/`](examples/) にあります。

## 配布物とマニフェスト

プラグインは ZIP 形式の `.svvmp` です。ZIP 直下に `plugin.toml` と各エントリーファイルを置き、親ディレクトリで包まないでください。識別子は `org.example.name` のような小文字 ASCII の reverse-domain ID です。

```toml
[plugin]
id = "org.example.sample"
name = "サンプル"
version = "1.0.0"
author = "作者"
description = "プラグインの説明"
api_version = 1

[[commands]]
id = "add-title"
name = "タイトルを追加"
kind = "external"
entry = "main.py"
description = "任意のコマンド説明"

[[commands.parameters]]
id = "text"
name = "テキスト"
type = "string"
default = "こんにちは"
```

`plugin` は `id`, `name`, `version`, `api_version = 1` が必須です。`author` と `description` は任意です。コマンドの `id`, `name`, `kind`, `entry` が必須で、`description` は任意です。`kind` は `external`, `wasm`, `lua`, `shader` のいずれかです。パラメーターは `id`, `name`, `type`, `default` が必須。型は `float`, `int`, `bool`, `string`, `color`（`#rrggbb`）, `choice`（`choices = ["a", "b"]`）です。数値には `min`, `max` を指定できます。`file` は external コマンド専用のファイルパス入力です。各コマンドの設定画面は同じパラメーター定義から作られ、ピン留めして移動できます。

音声プロバイダーは `voice = true` を `[plugin]` より前のトップレベルに記述し、`id = "voice"` の external command を定義します。これは通常のコマンド一覧には表示されません。

## external コマンド

`entry` はプラグインディレクトリ内の実行可能ファイルです。Python の場合は shebang と実行権限を設定します。SVVM はプラグインの作業ディレクトリをそのファイルのあるディレクトリにして、標準入力へ JSON を1件送り、標準出力から JSON を1件読みます。標準エラーはエラー診断用です。入力は最大 16 MiB、出力は最大 1 MiB、実行時間は最大 120 秒です。

```json
{
  "api_version": 1,
  "command": "add-title",
  "parameters": {"text": "字幕"},
  "frame": 0,
  "selected_clip": null,
  "selected_clips": [],
  "timeline": {"title": "動画", "tracks": []},
  "next_track_id": 2,
  "output_dir": "/project/generated-plugin-abcd"
}
```

`timeline` は追加シーンを除いたアクティブな Project の JSON です。選択 ID は未選択なら `null`、`selected_clips` は ID の配列です。`next_track_id` は現在のシーンで次に使われるトラック ID です。プラグインは次の形で返します。

```json
{"steps":[{"name":"svvm_add_text","arguments":{"track_id":1,"frame":0,"duration":90,"text":"字幕"}}],"message":"追加しました"}
```

`steps` は省略可能で、最大 100 件です。各ステップは `svvm_` MCP ツールの名前と引数を使います。プロジェクトを直接書き換えず、タイムライン操作は MCP ステップとして返してください。生成メディアは `output_dir` に書き、`svvm_add_media.source` には出力ファイルの絶対パスを渡せます。既存の相対 `clip.source` は `output_dir` の親（プロジェクトルート）を基準に解決します。

`quickstart` は `svvm_add_text` / `svvm_add_shape`、`wavgain` は選択 WAV の表示範囲を増幅し、新規トラックへ `svvm_add_media` で追加する例です。音声サンプルは PCM 16-bit WAV に限ります。

## Lua 5.4

`kind = "lua"` の `entry` は Lua のソースファイルです。チャンク引数 `...` で上記の入力をテーブルとして受け取り、結果のテーブルを返します。インタープリターは同梱です。例は [`examples/org.svvm.lua-captions/captions.lua`](examples/org.svvm.lua-captions/captions.lua) を参照してください。

```lua
local input = ...
return {steps = {{name = "svvm_add_text", arguments = {
    track_id = input.timeline.tracks[1].id, frame = input.frame,
    duration = 90, text = input.parameters.text
}}}}
```

基本関数の一部と `math`, `string`, `table`, `utf8` が使えます。ファイル・OS・モジュールの読み込み、バイナリチャンク、`print` は使えません。スクリプトは 1 MiB、Lua メモリーは 32 MiB、命令数は 1,000 万までです。Lua と WebAssembly は字幕・図形の追加や変形などの編集だけを返せます。外部素材を追加する処理には `external` を使ってください。

## WebAssembly

`kind = "wasm"` の `entry` は WebAssembly モジュールです。依存なし Rust の例は `examples/org.svvm.wasm-title/src/lib.rs` にあります。ビルド後、`title.wasm` を同じ例ディレクトリに置いてパッケージします。

```sh
rustup target add wasm32-unknown-unknown
rustc --edition=2024 --target wasm32-unknown-unknown --crate-type cdylib \
  -C panic=abort -O plugins/examples/org.svvm.wasm-title/src/lib.rs \
  -o plugins/examples/org.svvm.wasm-title/title.wasm
```

ゲストは `memory`, `alloc(len: i32) -> i32`, `run(ptr: i32, len: i32) -> i64` を export します。ホストは `alloc` が返した領域へ JSON UTF-8 を書いて `run` を呼びます。戻り値は上位 32 bit が出力ポインター、下位 32 bit が出力長で、その範囲に返却 JSON を置きます。入力・出力は各 16 MiB までです。JSON の返却形式は external と同じです。

## WGSL エフェクト／ジェネレーター

`kind = "shader"` のエントリーは次の関数を定義します。

```wgsl
fn effect(uv: vec2<f32>, color: vec4<f32>, time: f32) -> vec4<f32> {
    let strength = param(0u);
    return vec4<f32>(color.rgb * strength, color.a);
}
```

`param(index)` は数値パラメーターの ID を辞書順に並べた位置です。値は定数または `{ "from": 0.0, "to": 1.0 }` の時間変化です。`sample_image(uv)` で入力画像をサンプルできます。通常のエフェクトは選択した画像・動画に適用されます。`generator = true` をコマンドに付けると入力素材を使わず、未選択でも 3 秒の映像を生成します。`glow` はエフェクト、`waves` はジェネレーターの例です。

**非破壊で適用** は元クリップの `plugin_effect` にプラグイン ID、コマンド ID、設定値、有効状態を保存します。ソースコードは保存しません。通常速度でループしない静止画・動画ファイルが対象で、元の素材サイズで処理してから組み込みの映像エフェクトや変形をかけます。範囲書き出しでも `time` と `from` / `to` の基準はクリップ全体です。MCP では `svvm_plugin_command` に `non_destructive: true` と 1 件の `selected_clips` を渡します。省略時は別素材として出力します。

## 音声プロバイダー

`examples/org.svvm.espeak` は `espeak-ng` を使う任意依存のサンプルです。実行環境に `espeak-ng` が必要です。`action = "speakers"` には `{ "speakers": [{"name":"...","voice":"...","style":0}] }`、`action = "synthesize"` には `{}` を返します。合成入力には `text`, `voice`, `style`, `tuning`, 絶対 `output` WAV パスがあります。

## ローカルパッケージとカタログ

```sh
python3 plugins/package.py
```

Python 3.11 以上が必要です。この標準ライブラリのみのツールは `examples/*/plugin.toml` を読み、決定的な ZIP を `plugins/dist/<id>.svvmp` に作成し、SHA-256 と GitHub raw URL を含む `plugins/catalog.json` を更新します。別の raw URL prefix を使う場合は `--base-url URL` を指定します。Rust/WASM ソースを変更した場合は、先に上記の `rustc` コマンドで `.wasm` を再生成してください。

信頼できる配布元のプラグインだけを有効にしてください。プロジェクト内の非破壊エフェクトは、インストールして有効にしたシェーダーだけをプレビュー・書き出し時に実行します。プロジェクトを開くだけで外部コマンド・Lua・WASM が実行されることはありません。
