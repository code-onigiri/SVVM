# SVVM プラグイン SDK

SVVM Linux 版の独自プラグイン仕様です。YMM4 のプラグインとは互換性がありません。サンプルは [`examples/`](examples/) にあります。

## プロパティ表示を配布する（API 3）

以下の plugin.toml だけを ZIP 直下に入れ、拡張子を .svvmp にします。実行権限やコマンドは不要です。API 1・2 の既存パッケージは変更不要です。

~~~toml
[plugin]
id = "org.example.commentary"
name = "字幕編集"
version = "1.0.0"
api_version = 3
capabilities = ["ui.inspector"]

[inspector]
id = "org.example.commentary"
label = "実況字幕"
layout = "stacked"
top_left = false
properties = ["y", "x", "scale", "opacity"]
rows = [{property = "opacity", layout = "paired"}]
~~~

有効化後、プラグイン管理の「このプロパティ表示に切り替え」またはレイアウトメニューから選択します。表示 ID はプラグインと同一のドット区切り ID にしてください。rows は表示する項目ごとに一度だけ layout を上書きします。キー移動とキー編集の既定は全体の layout に従います。操作ボタンは actions = ["subtitles"] のように同じパッケージのコマンド ID を最大8件まで指定します。ボタンは設定画面を開き、切り替えだけではコマンドを実行しません。実例は [実況字幕](examples/org.svvm.nativecommentary/plugin.toml) を参照。

MCP の svvm_list_inspector_profiles は表示設定を読み取り専用で列挙します。表示を提供するプラグインが無効・削除・依存先不足になると標準表示に戻ります。セーフモードでは追加の表示を読み込みません。

## ワークスペースの構成（API 3）

[inspector] に次の配列を指定すると、グループの表示順を変更できます。指定した配列に含まれないグループを非表示にします。配列の省略時は従来の構成です。空配列・重複は不可です。

~~~toml
menus = ["file", "edit", "layout", "tools", "help"]
timeline = ["zoom", "add", "display", "library", "history", "edit", "navigate", "selection", "snap", "frame_image"]
preview = ["playback", "speed", "repeat", "control_points", "backward", "zoom", "seek", "forward", "volume", "meter"]
~~~

menus は5項目すべて必須です。timeline と preview には actions も置けます。操作ボタンは同じ UI パッケージのコマンドを開きます。[inspector.dock] の tree は preview / inspector / timeline / dialogue / media を1回ずつ含む二分木で、vertical は上下分割、ratio は先頭側の割合（0.05〜0.95）です。[設定例](examples/org.svvm.nativecommentary/plugin.toml)。別の UI に切り替えると元のドック配置を復元します。

## 別プロセスの UI（API 3）

GPUI に依存せず画面全体を置き換える場合は、[plugin] に frontend（直下の実行ファイル名）、capabilities = ["ui.frontend"]、permissions = ["process"] を指定します。[実況字幕デスク](examples/org.svvm.captiondesk/) は Python 3 と端末を使う例です。

~~~sh
python3 plugins/package.py --frontend captiondesk.svvmp
svvm --plugin-install captiondesk.svvmp
svvm --plugin-enable org.svvm.captiondesk
# 出所と内容を確認後、--trust-native と承認ハッシュを付けて有効化
svvm --ui org.svvm.captiondesk project.json
~~~

通常の起動やプロジェクトからは自動実行しません。明示的に起動すると、承認済み実行ファイル単体のコピーにプロジェクトのファイル名を第1引数で渡します。作業ディレクトリはプロジェクトの親です。UI が MCP クライアントとなり、標準出力へ JSON-RPC を1行ずつ送信・フラッシュし、標準入力から応答を読み取ります。ログには標準エラーを使用してください。UI の終了でセッションを閉じます。別プロセスでもサンドボックスではありません。

### 3D Studio（API 3・任意）

Python 3.11 以降で `python3 plugins/package.py --studio3d studio3d.svvmp` を実行し、パッケージをインストールします。`svvm --plugin-enable org.svvm.studio3d` の承認手順は上記と同じです。Blender 5.3、FFmpeg が必要です。`SVVM_BLENDER` には Blender 実行ファイル、`SVVM_3D_FONT` には日本語フォントのパスを指定できます。**シーンは外部ファイルを参照できるため、信頼できるものだけを使用してください。**

- `svvm --ui org.svvm.studio3d project.json` で Blender を開きます。既存の `.blend` またはシーン JSON を使う場合は環境変数 `SVVM_3D_SCENE` に指定します。3D ビュー右側の **SVVM → SVVM に送る** を押し、レンダリング完了後に Blender を閉じると、元を上書きせず `studio-*.svvm.json` を作成します。動画は「アニメーション全体」を選択します。視点や設定の変更は再送信で反映します。
- `drawing` は選択アイテムの深度判定・照明無効を変更します。`layers` は選択字幕と画像の基本位置・回転・倍率・Z を使って静止画を合成します。字幕の装飾・アニメーションは再現しません。`model` は GLB・glTF・OBJ・FBX・PMX を読み込みます。`scene` は JSON または .blend をレンダリングします。通常コマンドの制限は120秒で、長い動画は上記の UI を使います。
- **交差する3D平面**（`planes`）は Blender 不要の GPU エフェクトです。画像・動画 A に B を入力し、非破壊で適用します。B がタイムラインにも表示される場合は B を非表示にしてください。Y 回転と奥行き、焦点距離を変更すると、交差位置で画素ごとに前後が切り替わります。MCP では `non_destructive: true`、`selected_clips: [1]`、`parameters: {"inputs":{"overlay":2}}` のように指定します。
- 透過 PNG または透過 MOV と編集用 `scene.blend` を残します。生成後の素材はプラグインなしでもプレビュー・書き出しできます。読み込んだモデルのテクスチャ等は元ファイルを保持してください。
- MCP では `SVVM_MCP_PLUGINS=1` で `svvm_plugin_command` に `{"plugin":"org.svvm.studio3d","command":"scene","project":"p.json","output":"result.json","parameters":{"source":"studio.json","animate":true,"duration":30}}` を渡します。`svvm_set_clip_3d` は `clip_id`、`depth_test`、`unlit` を指定します。

`studio.json` の例（パスはプロジェクト基準、角度は度、フレームは0始まり）：

```json
{
  "items": [
    {"name":"Title","type":"text","text":"SVVM","extrude":0.08,"color":"#ffcc60","rotation":[0,-20,0]},
    {"name":"Ball","type":"sphere","location":[1.6,0,0],"metallic":0.6}
  ],
  "camera":{"location":[0,0,9],"target":[0,0,0],"dof":{"focus_object":"Title","fstop":4}},
  "lights":[{"type":"area","location":[2,3,4],"energy":500,"shadow":true}],
  "effects":[{"type":"particle_scatter","target":"Ball","count":75,"seed":7}],
  "render":{"engine":"cycles","samples":8}
}
```

`render.engine` は `eevee` / `cycles` / `workbench`。`world.hdri` に環境画像を指定できます。`effects` には `wind`、`lattice`、`soft_body`、`audio_reactive`（`wav` に PCM WAV）も指定できます。`lip_sync: {"object":"Face","shape_keys":["A","I"]}` は発話区間から簡易的に口形を切り替え、`wav: {"object":"Face","shape_key":"Open","path":"voice.wav"}` は音量に追従します。`blink: {"object":"Face","shape_key":"Blink"}` でまばたきを設定します。対象名はモデル内のメッシュ名です。PMX と `vmd: {"object":"Armature","path":"motion.vmd"}` には MMD Tools が必要です。`pose: {"armature":"Armature","video":"motion.mp4","model":"pose_landmarker_lite.task"}` には MediaPipe・OpenCV が入った Python を `SVVM_POSE_PYTHON` に指定し、モデルを別途用意します。

#### Iyahon D3D11 Renderer のプロジェクト

- **ネイティブ3D**：「合成・参照マット」を有効にして YMMP を読み込むと、立方体・球・円・円柱・円錐・トーラス・ベジェ曲線、非圧縮 IMSH1、プロジェクト配下の OBJ・GLB・glTF・PMX を Blender なしでプレビュー・書き出しできます。以前の変換で参照先が未登録の場合は元の YMMP を読み直してください。外部バッファ・画像・VMD はモデルのフォルダー以下に置き、モデルからの相対パスで指定します。素材を移動する場合は関連ファイルも一緒に移してください。
- **編集**：停止中にアイテムを選び、プレビュー上の操作点で移動・拡大縮小・回転します。Z で奥行き、X・Y の回転操作でモデルの向きを変更します。アニメーション中のローカル回転は対応する全キーを同じ角度だけずらします。連続する3Dアイテムと深度判定を有効にした画像・動画は深度を共有します。字幕、通常レイヤー、最前面指定の切り替え、個別の後処理で区切ります。透過はオブジェクト単位の奥行き順です。
- **光源と質感**：glTF の基本色テクスチャ・金属度・粗さ、PMX のテクスチャに対応します。Iyahon の平行光・点光源・スポット・面光源は同時に16個まで。影は平行光1灯分です。モデルの `ShadowStrength`（0〜1）で強さを指定できます。環境アイテムの `OverrideEnvironmentMap` を有効にし、`EnvironmentMapPath` にプロジェクト配下の正距円筒図法の Radiance `.hdr` を指定すると、反射と環境光に使います。
- **glTF・GLB**：スキニング、移動・回転・拡縮、モーフを再生します。SVVM の `ShapeParameter` で `AnimationIndex`（0始まり）、`AnimationSpeed`（倍率）、`AnimationOffsetSeconds`（秒）、`AnimationLoop` を指定できます。`EnableAnimation` を false にすると初期姿勢になります。
- **PMX**：`VmdFilePath`、`VmdLoop`、`VmdSpeed`、`VmdOffsetFrame`、`VmdApplyMorphs` に対応。保存したポーズ、表情、まばたきも反映します。`EnableIK` は既定で有効です。`EnableSpringBone` で髪や衣装を揺らし、`SpringEnableColliders` で当たり判定を切り替えます。剛体間の衝突は簡易計算です。`LipSyncMode` は 1 で自動、2 で読み仮名の母音、3 で音量から「あ」の開きを求めます。`LipSyncCharacterName` で話者を絞れます。
- **映像エフェクト**：画像・動画・テキストやモデルに設定した立体化、変形、配置、パーティクル、材質、中心点を読み込みます。カメラパスや輪郭・大気・被写界深度は同時に描画する3Dグループに作用します。個別設定は元の YMMP で無効にできます。
- **3Dビューで編集**：モデルを選択してプレビュー右上から開きます。「ツール → 3Dワークスペース」からも開けます。アウトライナーから図形・モデル・光源・環境を追加できます。レイアウトで `G`（移動）、`R`（回転）、`S`（拡縮）→ 軸 → 数値 → Enter。`Esc` で取り消し。`N` で数値パネルを切り替えます。
- **視点と編集**：中ドラッグで周回、Shift＋中ドラッグで平行移動、`Z` でワイヤー、`0` で通常表示に戻します。これらは書き出しに含まれません。「メッシュ」で静的形状を編集すると埋め込みメッシュに変わります。元のファイルは変更しません。`1`・`2`・`3` で頂点・辺・面を選び、`E` で押し出し、`F` で面を作成します。
- **ノード**：シェーディングまたはジオメトリノードの「基本構成を追加」で開始します。ノードを選んで右欄の出力を押し、接続先ノードを選んで入力を押します。出力を選ばずに入力を押すと接続を解除します。ベクトルは `[1,0,0]` のように入力します。Shift＋クリックで複数選択してコピーすると、選択内の接続も貼り付けられます。ベイクは現在の形状を別アイテムにします。元のアイテムと重なるので片方を非表示にしてください。元のテクスチャやUVはベイクされません。
- **骨格と表情**：「メッシュ」で人型リグを生成すると頂点にウェイトを自動割当します。修正は頂点とボーンを選び、ウェイトを入力して「選択頂点へ」。名前と移動量（ΔX・ΔY・ΔZ）を入力して「選択頂点の差分を保存」するとシェイプキーになります。「リグ・アニメ」でウェイトのアニメーション、ボーンのポーズキーを設定できます。頂点番号を保持するため、リグやシェイプキーがある間は頂点の追加・削除ができません。
- **2Dノード**：「ツール → ノードエディター」で開きます。右クリックで追加、中ドラッグで移動、Ctrl＋ホイールで拡縮、`F` で全体を表示します。音声リングはミックス音声の帯域ごとに大きさが変わります。700～707 は SVVM 独自のノードです。YMMP に保存して SVVM で開き直せますが、他のソフトで同じ絵になるとは限りません。
- **共有**：「ノードライブラリ」で選択したノードと内部接続を名前付きで保存できます。`presets` 対応プラグインで配布する場合は `presets.json`（字幕がなければ `{"version":1,"styles":[]}`）と `nodes.json` を同梱してください。後者の例は `{"version":1,"groups":[{"name":"星","geo":true,"graph":{"Nodes":[{"Id":1,"Type":700,"StringParams":{"Shape":"Star"}}],"Links":[]}}]}` です。シェーディング用は `geo:false`。挿入したノードはプロジェクトにコピーされます。
- **MCP**：`svvm_list_2d_graph_presets` で名前を調べ、`svvm_add_2d_graph_preset` に `project`、新しい `output`、`track_id`、`frame`、`duration`、`preset` を渡します。`svvm_get_2d_graph_catalog` で端子を確認し、`svvm_get_2d_graph` で読み出した `graph` を編集して `svvm_set_2d_graph` で置換するか、`svvm_add_2d_graph` で別のアイテムとして追加します。
- **2ボーンIK**：親とその親を持つ終端ボーンを選び、ΔX・ΔY・ΔZ にメッシュ座標での目標位置、Pole に曲げる側の点を入力して保存します。目標を変更する場合は同じ終端を選んで再度保存します。
- **カメラパス**：「エフェクト」で追加し、フレーム番号でキーへ移動します。複製は30フレーム後に挿入します。「往復を追加」は終点を折り返し地点にします。TimeBezier は全体、SegmentBezier は選択区間の時間カーブです。
- **描画設定**：内蔵GPUでは3Dノイズのボリューム、等値面、表面表示と、Workbenchの単色・ランダム色・法線表示などに対応します。Cyclesで合成するには、Blenderと3D Studioを導入して環境アイテムの「3D Studioで合成」を使います。内蔵プレビューはCyclesではありません。
- **モデルの編集情報**：OBJ の MTL、パーツごとの表示と変形、埋め込みメッシュ、モディファイア、マテリアル・ジオメトリノードを再生します。外部画像はプロジェクト配下に配置してください。レイヤー参照は読み込み時のレイヤー番号を使い、循環を避けるため変形前の形状・素材を参照します。音声リアクティブは再生用のミックスを解析します。陰影、物理、ノードの計算結果は元のプラグインと異なる場合があります。
- **使い分け**：複雑な物理演算、独自のノード・エフェクトには下記の 3D Studio を使用し、変換後は元の3Dレイヤーを非表示にしてください。

- **設定の保持**：通常の YMMP 読み込み・保存で、Iyahon の図形と映像エフェクトの独自設定を保持します。読み込みだけでは外部コードは起動しません。SVVM 側で参照先を変更したり、プロジェクトを移動した場合は別途モデルやテクスチャのパスを確認してください。
- **表示**：元の `.ymmp` を `scene` で指定するか、変換済みプロジェクトの「読み込んだYMM4の3Dアイテムを合成」（`iyahon`）を実行してください。未選択なら表示中の独自アイテムと深度判定が有効な素材を使います。選択時は光源・環境も含めて指定します。現在位置から指定した長さを合成します。3D シーンは新しいトラックに追加されるので、元画像と重なる場合はそちらを非表示にします。編集するには `SVVM_3D_SCENE` に `.ymmp` または作成した `.blend` を指定します。
- **深度合成**：`model`・`scene`・`iyahon` で「ライブ合成用の深度を追加」（`depth_map: true`）を有効にします。3D 映像と非表示の深度素材が追加されます。映像側に「モデルと素材を深度合成」を非破壊で適用し、深度素材と別の画像・動画を入力してください。焦点距離をカメラに合わせ、素材の距離・Y回転で交差位置を調整します。MCP の例（映像が 3、深度が 4、素材が 2 の場合）：
  ```json
  {"project":"studio.json","output":"mixed.json","plugin":"org.svvm.studio3d","command":"depth","selected_clips":[3],"non_destructive":true,"parameters":{"inputs":{"depth":4,"overlay":2},"distance":1000,"focal":1000,"yaw":15}}
  ```
- **制約**：深度はカメラから約 6400 px までの最前面のみです。映像と同じ長さ・解像度で使い、深度素材を色補正・非可逆圧縮しないでください。SVVM 内でライブ更新されるのは合成部分です。モデル、照明やカメラを変更した場合は再レンダリングが必要です。YMM4 の DLL は直接実行しません。独自ノード・物理・半透明・輪郭・パーティクル・リグ・アニメーションは一部近似または非対応で、元の描画との一致は保証されません。

検証：`blender -b --factory-startup --python-exit-code 1 -P plugins/examples/org.svvm.studio3d/check.py -- studio3d.svvmp`。

## 共有ライブラリ（API 2）

`kind = "native"`、権限 `native`、機能 `timeline.edit`。ライブラリはアーカイブ直下に置きます。Rust の例は [実況字幕](examples/org.svvm.nativecommentary/src/lib.rs) と [SDK](sdk-native/src/lib.rs) を参照。本体を再リンクする必要はありません。

~~~sh
cargo build --release -p svvm_native_commentary
python3 plugins/package.py --native target/release/libsvvm_native_commentary.so
svvm --plugin-install target/release/org.svvm.nativecommentary.svvmp
svvm --plugin-list
svvm --plugin-enable org.svvm.nativecommentary
# 出所、権限、バイナリを確認後、上のコマンドに --trust-native と表示された承認ハッシュを追加
svvm --plugin-run org.svvm.nativecommentary subtitles project.json result.json params.json
svvm --plugin-disable org.svvm.nativecommentary
~~~

params.json 例: `{"lines":"実況：開始！\n解説：注目です。","duration":90}`。macOS は .dylib を指定。承認ハッシュはマニフェストと全ライブラリの SHA-256 をまとめて照合します。変更後は再承認が必要です。**サンドボックスではありません。初期化・終了処理と依存ライブラリを含め、本体と同じ権限で実行します。** セーフモードでは実行しません。

初回実行時にプラグインごとの専用プロセスでロードします。無効化・更新・削除・管理画面の「再読み込み」でプロセスを終了します。依存先が無効になった場合も実行中の結果は破棄されます。終了処理が必ず呼ばれるとは限りません。ファイルなどへの書き込みは取り消せません。MCP は svvm_list_plugins で検出、SVVM_MCP_PLUGINS=1 のときのみ svvm_plugin_command と svvm_reload_plugins（任意の plugin ID、未指定は全件）が利用できます。MCP に承認操作はありません。

C ABI: `int32_t svvm_plugin_v1(const uint8_t *input, size_t len, void (*emit)(void *, const uint8_t *, size_t), void *ctx)`。UTF-8 JSON 入力、同期 emit の合計は 1 MiB まで。成功は 0 と JSON、失敗は非 0 と UTF-8 エラー。並列呼び出しに対応し、ポインタの保持、復帰後のコールバック・スレッド、ABI を跨ぐ例外は禁止。

## 外部プレビューエンジン（API 3）

[単色背景の例](sdk-native/examples/solid_preview.rs) は、指定フレームに表示する映像がなく、背景が不透明ならその色で画面を塗ります。[plugin.toml](sdk-native/examples/solid_preview/plugin.toml) の `[plugin]` に `preview = "libsolid_preview.so"`、`capabilities = ["preview.render"]`、`permissions = ["native"]` を指定します。`[[commands]]` は不要です。ライブラリは ZIP 直下に置き、コマンドや `frontend` とは別のファイル名にします。`[inspector]` の `preview` は操作ボタンの並びで、描画処理とは別です。

Linux / macOS でリポジトリ直下からビルドし、OS ごとにパッケージを作成します。macOS ではマニフェストのファイル名も `.dylib` に変えます。

```sh
cargo build --release -p svvm_native_sdk --example solid_preview
ext=so
if [ "$(uname -s)" = Darwin ]; then ext=dylib; fi
dir=$(mktemp -d)
sed "s/libsolid_preview\\.so/libsolid_preview.$ext/" \
  plugins/sdk-native/examples/solid_preview/plugin.toml > "$dir/plugin.toml"
zip -j "$dir/solid_preview.svvmp" "$dir/plugin.toml" "target/release/examples/libsolid_preview.$ext"
svvm --plugin-install "$dir/solid_preview.svvmp"
svvm --plugin-enable org.example.solidpreview
```

初回の有効化では承認ハッシュが表示されます。出所・マニフェスト・バイナリを確認し、信頼できる場合だけ `svvm --plugin-enable org.example.solidpreview --trust-native SHA256` の `SHA256` を表示された値に置き換えて実行します。変更後は再承認が必要です。**専用プロセスはサンドボックスではありません。有効化すると、プレビュー時に本体と同じ権限で自動実行され、プロジェクト全体が渡されます。**

自動選択時は有効なエンジンを ID 順に試します。辞退・エラー・不正な出力では次の候補に進み、どれも描画できなければ組み込み GPU、次に FFmpeg を使います。FFmpeg のみの設定やセーフモードでは外部エンジンを実行しません。

`[plugin]` の `preview_static = true` は、ホストが静止区間（[`caption_span`](renderer/src/export/stills.rs) の開始フレーム以上、終了フレーム未満）内で結果を再利用してよいという宣言です。`project`、`scene`、`playing`、出力寸法が同じなら、区間内のどの `frame` でも **描画するか辞退するかの判断が同じで、描画する場合は全画素の値も同じ** でなければなりません。映像のない空白区間、静止した字幕の表示中、入れ子のシーンを含む静止区間も対象です。

単色背景の例では、背景が不透明なら空白区間では同じ背景色を返し、映像がある区間では常に辞退します。フレーム番号を描いたり、特定のフレームだけ辞退したりする場合は省略してください。既定値は `false` です。`preview` のないプラグインでは `true` にできません。

C ABI は上記 `svvm_plugin_v1` と同じ引数・戻り値で、シンボルは `svvm_preview_v1` です。入力は UTF-8 JSON で、`api_version`（3）、`project`（追加シーンを含む Project）、`scene`（`usize`、0 はルート、1 以降は `additional_scenes[scene - 1]`）、`frame`（`u64`）、`playing`（真偽値）、`width`・`height`（`u32`、縮小後の出力寸法、最大 1280 × 720）を渡します。

- 成功は 0。同期 `emit` で左上から行順に、各画素を B・G・R・A（各 8 bit、A は 255）の順で返します。ヘッダー・行末の余白・JSON は不要で、合計は正確に `width * height * 4` バイトです。コマンドの 1 MiB 出力制限は画像には適用しません。
- 非対応のフレームでは何も出力せず 0 を返します。失敗は UTF-8 のエラー文を出力して非 0 を返します。
- Rust では `svvm_native_sdk::export_preview!(render);` に `fn render(request: Value) -> Result<Option<Vec<u8>>, String>` を渡します。成功は `Ok(Some(pixels))`、辞退は `Ok(None)`、失敗は `Err(message)` です。panic をエラーとして返すには `panic = "unwind"` を使います。

## プロパティ表示の追加（実験版）

`$XDG_DATA_HOME/svvm/profiles/`（既定は `~/.local/share/svvm/profiles/`）に以下のような `studio.toml` を置き、管理画面で「再読み込み」すると、レイアウトメニューから選べます。スクリプトは実行しません。

```toml
id = "org.example.studio"
label = "収録用・左上原点"
layout = "stacked"
top_left = true
```

`layout` は `native`（現在値）、`stacked`（開始・終了を上下に表示）、`paired`（左右に表示）、`keys`（前後のキーへ移動）のいずれかです。`top_left` は X・Y の表示と数値入力の原点だけを変え、プロジェクトや MCP の値は変えません。新しい種類のコントロールには本体側の対応が必要です。

[同梱例](profiles/)の `id`、`label`、`layout`、`top_left` が必須です。任意の `properties = ["x", "y", "z", "rotation", "scale", "opacity"]` で描画欄の表示項目と順序を指定できます。`key_navigation`（前後移動）と `key_edit`（キー追加・削除）は個別に指定でき、省略時は `stacked` のみ両方オフです。通常ファイルのみ、1件4 KiB まで、ディレクトリの先頭128件を探索します。同梱 ID は上書きできません。セーフモードでは同梱分だけを読み込みます。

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

`plugin` は `id`, `name`, `version`, `api_version` が必須です。API v1 の既存マニフェストはそのまま有効です。`author` と `description` は任意です。API v2 は次の任意フィールドを認識します（省略時は空配列）。

```toml
[plugin]
id = "org.example.sample"
name = "サンプル"
version = "2.0.0"
api_version = 2
capabilities = ["timeline.edit"]
dependencies = ["org.example.library"]
platforms = ["linux"]
permissions = ["process"]
```

v2 の `platforms` は `linux`、`macos`、`any` のいずれかを指定します。省略・空配列・`any` は制限なしです。ホストと一致しない指定、未知の値、重複、自己依存は拒否します。`macos` は対象 OS の宣言で、Metal の実機動作を保証するものではありません。依存先は先にインストールして有効にしてください。更新・ロールバック後には再度有効化が必要です。

| コマンド | permission | capability |
|---|---|---|
| external | `process` | `timeline.edit`（音声は `voice`） |
| wasm / lua | `wasm` / `lua` | `timeline.edit` |
| shader | `shader` | `shader.effect`（生成には `media.generate` も必要） |

コマンドの `id`, `name`, `kind`, `entry` が必須で、`description` は任意です。パラメーターは `id`, `name`, `type`, `default` が必須。型は `float`, `int`, `bool`, `string`, `color`（`#rrggbb`）, `choice`（`choices = ["a", "b"]`）です。数値には `min`, `max` を指定できます。`file` は external と importer のファイル入力です。設定画面は同じ定義から作られ、ピン留めして移動できます。

`choice` の選択肢は重複しない文字列で指定し、`default` にはそのいずれかを指定してください。

音声プロバイダーは `voice = true` を `[plugin]` より前のトップレベルに記述し、`id = "voice"` の external command を定義します。これは通常のコマンド一覧には表示されません。

## API v2 security contract

SDK v2 checks `linux`, `macos` or `any` against the host at install and load. An empty or omitted list is unrestricted. This is not a macOS certification. Dependencies must already be enabled. Permissions declare runner requirements; they do not sandbox external commands. Safe mode disables execution. Updates and rollbacks require fresh approval.

## v2 の拡張登録

[SDK Studio](examples/org.svvm.studio/plugin.toml) はパネル・解析・トランジション・合成の実例です。`svvm --plugin-validate DIRECTORY` の `extensions` で登録内容を確認できます。MCP から使う v2 コマンドだけに `expose = true` を指定します。実行には別途 `SVVM_MCP_PLUGINS=1` が必要です。

`[[commands]]` の `kind` に対応する capability と permission を `[plugin]` に列挙します。次の Lua 拡張は `lua` 権限が必要で、編集を返すものには `timeline.edit` も必要です。

| kind | capability・追加権限 | 入出力 |
|---|---|---|
| panel | panel | `layout = [{title="項目", fields=["title"]}]` で入力をグループ化。編集 steps を返す |
| importer | importer, file.read | file 1 個の UTF-8 本文（最大 1 MiB）を `input.content` で受け取る |
| motion / expression / property | 同名 | 選択クリップの変形・キーの設定と削除 |
| audio_effect | audio.effect, audio.read | 選択クリップの音声設定、エコー、フェード |
| character | character | `character` に選択立ち絵の変更先名を返す |
| asset | asset, asset.read | `input.asset` の ID・サイズ・SHA-256 を参照し、備考を変更 |
| analyzer | audio.analyze, audio.read | `input.audio` の peak、rms、100 ms ごとの windows を解析。`message` と `analysis` を返す。編集不可 |
| exporter / job | 同名, file.write | `filename` と UTF-8 の `output` を新規生成フォルダーに保存。編集不可 |

`transition` は `shader.transition`、`shader` は `shader.effect` と、いずれも `shader` 権限を使います。`inputs = [{id="base",name="元",kind="texture"},{id="second",name="合成",kind="texture"}]` の順に素材を指定します。`texture` は画像と動画の両方、`image` / `video` は片方だけです。トランジションは2入力、通常の効果は最大8入力。WGSL の `sample_input(1u, uv)` は2番目の素材、`uniforms.progress` は進行率です。非破壊効果の追加素材は `parameters.inputs = {"second": 123}` のようにパスではなくクリップ ID で保存します。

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

API 2 以降の Lua コマンドで `[[commands]]` に `voice_report = true` を指定すると、発話集計用の読み取り専用入力になります。渡すのは `api_version`、`command`、`parameters`、`frame` と `timeline` のみです。`timeline` は `frame_rate_num`、`frame_rate_den`、`voices` を含み、各発話には `id`、`character`、`start_frame`、`duration_frames` だけが入ります。未選択ならシーン内の全ボイス、選択中なら選択したボイスだけが対象です。空でない `message` を返してください。`steps` は使えません。

発話集計の戻り値には `targets = {{label = "空白へ移動", frame = 120}}` のように移動先を最大2件追加できます。ラベルは空白だけでない12文字以内、フレームは0以上、対象ボイスの最終終了フレーム未満です。GUI は移動ボタンを表示し、MCP は `targets` 配列を返します。移動先がないときは `targets` を省略します。

通常のコマンドの場合：
`timeline` は追加シーンを除いたアクティブな Project の JSON です。選択 ID は未選択なら `null`、`selected_clips` は ID の配列です。`next_track_id` は現在のシーンで次に使われるトラック ID です。プラグインは次の形で返します。

```json
{"steps":[{"name":"svvm_add_text","arguments":{"track_id":1,"frame":0,"duration":90,"text":"字幕"}}],"message":"追加しました"}
```

`steps` は省略可能で、最大 100 件です。各ステップは `svvm_` MCP ツールの名前と引数を使います。プロジェクトを直接書き換えず、タイムライン操作は MCP ステップとして返してください。生成メディアは `output_dir` に書き、`svvm_add_media.source` には出力ファイルの絶対パスを渡せます。既存の相対 `clip.source` は `output_dir` の親（プロジェクトルート）を基準に解決します。

`quickstart` は `svvm_add_text` / `svvm_add_shape`、`wavgain` は選択 WAV の表示範囲を増幅し、新規トラックへ `svvm_add_media` で追加する例です。音声サンプルは PCM 16-bit WAV に限ります。

## Lua 5.4

`svvm_align_captions` は `{"ids":[1,2],"y":200}`、`svvm_set_voice_volume` は `{"ids":[3,4],"volume":80}` で複数の字幕・ボイスをそれぞれ1ステップで編集します。対象外の種類、ロック済み、該当する座標・音量・定位にキーのあるクリップは変更しません。ID は現在のシーンに存在する必要があります。`bundled/` の標準パッケージは外部から置き換えられません。標準 Lua に限り、選択中のクリップに `svvm_add_effect` と `svvm_set_text_style` を使えます。

例：`svvm --plugin-run org.svvm.bundled.motion apply project.json result.json params.json 42` は現在のシーンのクリップ 42 にモーションレシピを適用します。`params.json` は `{"recipe":"漫画ツッコミ","frames":18}` のように指定します。末尾のクリップ ID は順に `selected_clips` に入り、先頭が `selected_clip` です。MCP では `svvm_plugin_command` に `selected_clips: [42]` を渡します。選べる演出は `svvm_list_plugins` の `parameterSchema` を参照してください。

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

複数の非破壊エフェクトでは `plugin_effect` が先頭、`plugin_effect.stack` が 2 件目以降の配列です。有効な行を上から順に処理し、直前の出力を次の入力にします。数値のキーは `{"keyframes":[{"frame":0,"value":0.0},{"frame":30,"value":1.0}]}` のようにクリップ先頭からの相対フレームで指定します。区間内は線形補間し、区間外は端点の値を保ちます。

## ソース同梱のネイティブ機能

`native/<id>/plugin.rs` と `native.toml` はビルド時に収集します。ID は英小文字始まりの英小文字・数字・下線です。実行権限は本体と同じなので、信頼できるソースだけを組み込んでください。利用者のプラグインディレクトリから Rust は読みません。

- [合成](native/composite/native.toml) のように分類・表示順・名前・状態を指定します。`preview` は BGRA 画像を返す関数です。非対応なら `None` を返し、次の候補、最後に FFmpeg へ渡します。
- [音声](native/speech/) のように `cli` と `mcp` に所有するコマンド名を列挙します。`cli.rs` の `run`、`mcp.rs` の `register` と `call` が自動登録されます。`mcp_mode` は Edit（既定）・Generate・Export・Read。既存名の重複は許可されません。別の機能も必要なコマンドは `requires = { svvm_generate_scenario = "speech" }` のように指定します。
- [ワークスペース](native/workspace/) で `editor` に指定する起動関数は全体で1つです。編集メニューには `[[editors]]`、接続メニューには `[[connections]]` を使用します。無効化は編集入口に適用し、保存済み素材の再生には適用しません。

## 音声プロバイダー

話者一覧と音声合成のどちらでも、入力の `api_version` は `plugin.toml` で宣言したバージョン（1、2、3）です。

`examples/org.svvm.espeak` は `espeak-ng` を使う任意依存のサンプルです。実行環境に `espeak-ng` が必要です。`action = "speakers"` には `{ "speakers": [{"name":"...","voice":"...","style":0}] }`、`action = "synthesize"` には `{}` を返します。合成入力には `text`, `voice`, `style`, `tuning`, 絶対 `output` WAV パスがあります。

## ローカルパッケージとカタログ

カタログ項目に任意の文字列 `category` を指定できます。旧版の SVVM でも利用するカタログでは省略してください。

外部ツール向けの [catalog-v2.json](https://raw.githubusercontent.com/code-onigiri/SVVM/main/plugins/catalog-v2.json) も同時に生成します。従来の各項目に `author`（未指定は空文字）、`api_version`、`platforms`（`linux` / `macos` / `any`）、`dependencies`（依存プラグイン ID の配列）、`runtimes`（`wasm` / `lua` / `wgsl` / `external` の配列）を追加します。`any` は OS 制限の宣言なしを意味し、動作保証ではありません。`external` は Python など別途実行環境が必要です。SVVM 本体には引き続き `catalog.json` を指定してください。

```sh
python3 plugins/package.py
```

Python 3.11 以上が必要です。この標準ライブラリのみのツールは `examples/*/plugin.toml` を読み、決定的な ZIP を `plugins/dist/<id>.svvmp` に作成し、SHA-256 と GitHub raw URL を含む `plugins/catalog.json` を更新します。別の raw URL prefix を使う場合は `--base-url URL` を指定します。Rust/WASM ソースを変更した場合は、先に上記の `rustc` コマンドで `.wasm` を再生成してください。

信頼できる配布元のプラグインだけを有効にしてください。プロジェクト内の非破壊エフェクトは、インストールして有効にしたシェーダーだけをプレビュー・書き出し時に実行します。プロジェクトを開くだけで外部コマンド・Lua・WASM が実行されることはありません。
