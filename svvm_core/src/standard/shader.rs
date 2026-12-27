use super::*;

pub const DEFAULT: &str = "Texture2D InputTexture : register(t0);\nSamplerState InputSampler : register(s0);\nfloat4 main(float4 pos : SV_POSITION, float4 posScene : SCENE_POSITION, float4 uv : TEXCOORD0) : SV_Target {\n    float4 color = InputTexture.Sample(InputSampler, uv.xy);\n    return color;\n}";

pub(super) const SPECS: &[Spec] = &[
    spec(
        "HlslPixelShaderCodeEffect",
        "HLSLピクセルシェーダーコード",
        "加工",
        &[
            fixed("InputExpand", "入力拡張", 0., 0., 2000.),
            fixed("OutputExpand", "出力拡張", 0., 0., 2000.),
            anim("Value0", "値 0", 0., -100000., 100000.),
            anim("Value1", "値 1", 0., -100000., 100000.),
            anim("Value2", "値 2", 0., -100000., 100000.),
            anim("Value3", "値 3", 0., -100000., 100000.),
        ],
    )
    .text("Source"),
    spec(
        "HlslPixelShaderFileEffect",
        "HLSLピクセルシェーダーファイル",
        "加工",
        &[
            fixed("InputExpand", "入力拡張", 0., 0., 2000.),
            fixed("OutputExpand", "出力拡張", 0., 0., 2000.),
            anim("Value0", "値 0", 0., -100000., 100000.),
            anim("Value1", "値 1", 0., -100000., 100000.),
            anim("Value2", "値 2", 0., -100000., 100000.),
            anim("Value3", "値 3", 0., -100000., 100000.),
        ],
    )
    .file("File"),
];
