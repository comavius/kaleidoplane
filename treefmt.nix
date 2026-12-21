{ inputs, ... }:
{
  imports = [ inputs.treefmt-nix.flakeModule ];

  perSystem = { rustToolchain, ... }: {
    treefmt = {
      projectRootFile = "flake.nix";
      programs.nixfmt.enable = true;
      programs.rustfmt = {
        enable = true;
        edition = "2024";
        package = rustToolchain;
      };
      settings.global.excludes = [
        "playground/**"
        "**/target/**"
      ];
    };
  };
}
