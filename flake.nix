{
  description = "Flaxative, a native desktop client for Fluxer";

  inputs.nixpkgs.url = "github:nixos/nixpkgs/nixos-unstable";

  outputs = {
    self,
    nixpkgs,
  }: let
    inherit (nixpkgs.lib) fileset genAttrs getExe;
    # The pinned native archives are available for Linux x86-64.
    supportedSystems = ["x86_64-linux"];
    forSupportedSystems = f: genAttrs supportedSystems (system: f system nixpkgs.legacyPackages.${system});
    formatterSystems = ["x86_64-linux" "aarch64-linux" "aarch64-darwin"];
    src = fileset.toSource {
      root = ./.;
      fileset = fileset.difference ./. (fileset.unions [./flake.nix ./flake.lock ./nix]);
    };
  in {
    packages = forSupportedSystems (_: pkgs: let
      flaxative = pkgs.callPackage ./nix/package.nix {
        inherit (pkgs.rustPackages_1_100) rustPlatform;
        inherit src;
        gitSha = self.rev or "unknown";
      };
    in {
      inherit flaxative;
      default = flaxative;
    });

    checks = forSupportedSystems (system: pkgs: let
      inherit (self.packages.${system}) flaxative;
    in {
      startup = pkgs.runCommand "flaxative-check-startup" {} ''
        ${getExe flaxative} --help > "$out"
      '';

      desktop =
        pkgs.runCommand "flaxative-check-desktop" {
          nativeBuildInputs = [pkgs.desktop-file-utils];
        } ''
          desktop_file="${flaxative}/share/applications/flaxative.desktop"
          desktop-file-validate "$desktop_file"
          grep -Fx 'Exec=${getExe flaxative} %U' "$desktop_file"
          grep -Fx 'Icon=flaxative' "$desktop_file"
          test -s "${flaxative}/share/icons/hicolor/48x48/apps/flaxative.png"
          test -s "${flaxative}/share/icons/hicolor/scalable/apps/flaxative.svg"
          touch "$out"
        '';
    });

    devShells = forSupportedSystems (system: pkgs: {
      default = pkgs.callPackage ./nix/dev-shell.nix {
        inherit (self.packages.${system}) flaxative;
        inherit (pkgs.rustPackages_1_100) cargo clippy rustfmt;
      };
    });

    formatter = genAttrs formatterSystems (system: nixpkgs.legacyPackages.${system}.alejandra);
  };
}
