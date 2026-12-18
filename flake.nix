{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-parts.url = "github:hercules-ci/flake-parts";
    flake-parts.inputs.nixpkgs-lib.follows = "nixpkgs";
  };

  outputs = inputs:
    inputs.flake-parts.lib.mkFlake { inherit inputs; } {
      systems = [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ];

      perSystem = { pkgs, ... }: let
        defaultShell = pkgs.mkShell {
          packages = [ pkgs.cargo pkgs.rustc pkgs.lld ]
            ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.pkg-config ];
          buildInputs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.alsa-lib ];
          shellHook = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
            # Iced and wgpu load these libraries at runtime.
            export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath (with pkgs; [
              libx11
              libxcursor
              libxi
              libxkbcommon
              libxrandr
              vulkan-loader
              wayland
            ])}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
          '';
        };
        webGraphicsLibraries = with pkgs; [ libGL libxcb ];
      in {
        devShells.default = defaultShell;
        devShells.web = pkgs.lib.mkIf pkgs.stdenv.hostPlatform.isLinux (defaultShell.overrideAttrs (old: {
          nativeBuildInputs = (old.nativeBuildInputs or []) ++ (with pkgs; [
            cmake
            curl
            m4
            perl
            python3
            rustPlatform.bindgenHook
            which
          ]);
          buildInputs = old.buildInputs ++ [ pkgs.fontconfig ] ++ webGraphicsLibraries;
          shellHook = old.shellHook + ''
            export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath webGraphicsLibraries}:$LD_LIBRARY_PATH"
          '';
          NIX_CFLAGS_COMPILE = "-Wno-error=format-security";
        }));
      };
    };
}
