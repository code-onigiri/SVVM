{
  description = "SVVM app and DynamicAero2 GPUI library development environment";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      eachSystem = nixpkgs.lib.genAttrs systems;
    in {
      packages = eachSystem (system:
        let
          pkgs = import nixpkgs {
            inherit system;
            config.allowUnfreePredicate = pkg: nixpkgs.lib.getName pkg == "voicevox-onnxruntime";
          };
          # Model 0 includes ずんだもん (normal style 3). Avoid fetching the entire VVM archive.
          model = pkgs.fetchurl {
            url = "https://raw.githubusercontent.com/VOICEVOX/voicevox_vvm/0.16.4/vvms/0.vvm";
            hash = "sha256-kX5ZLK6SoC+3ZovZ4WjfTjnIqy9TAsK+cZBscOxOLfI=";
          };
          core = pkgs.voicevox-core.overrideAttrs (prev: {
            passthru = prev.passthru // {
              models = pkgs.linkFarm "svvm-voice-models" { "0.vvm" = model; };
            };
          });
          python = pkgs.python3.withPackages (ps: [ ps.psd-tools ]);
        in {
          voicevox = pkgs.voicevox-engine.override { voicevox-core = core; };
          zundamon = pkgs.writeShellScriptBin "zundamon" ''
            exec ${python}/bin/python ${./zundamon.py} "$@"
          '';
        });
      devShells = eachSystem (system:
        let
          pkgs = import nixpkgs { inherit system; };
          rnnoiseModel = pkgs.fetchurl {
            url = "https://raw.githubusercontent.com/GregorR/rnnoise-models/3eee541a283fd3b8f81b85b1748e3b9ccbefa04d/somnolent-hogwash-2018-09-01/sh.rnnn";
            hash = "sha256-cLtmhesMKh0Y4pGNyj+/vTkxcBCxgC6xtupzqS8/3sA=";
          };
          fontDirectories = [ pkgs.dejavu_fonts pkgs.noto-fonts-cjk-sans ];
        in {
          default = pkgs.mkShell {
            CARGO_TARGET_DIR = "/tmp/svvm-cargo-target";
            SVVM_RNNOISE_MODEL = rnnoiseModel;
            packages = with pkgs; [
              cargo rustc rustfmt clippy pkg-config ffmpeg-full curl
              (python3.withPackages (pythonPackages: [ pythonPackages.pillow ]))
              imagemagick xorg-server
              self.packages.${system}.zundamon
            ];
            nativeBuildInputs = with pkgs; [ pkg-config ];
            buildInputs = with pkgs; [
              alsa-lib
              fontconfig freetype glib
              libxkbcommon libx11 libxcursor libxi libxrandr libxrender
              libxfixes libxcb
              wayland libGL vulkan-loader
              mesa
              openssl
            ];
            FONTCONFIG_FILE = "${pkgs.makeFontsConf { inherit fontDirectories; }}";
            SVVM_LAVAPIPE_ICD = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (with pkgs; [
              alsa-lib fontconfig freetype glib libxkbcommon libx11
              libxcursor libxi libxrandr libxrender libxfixes libxcb
              wayland libGL vulkan-loader openssl
            ]);
          };
        });
    };
}
