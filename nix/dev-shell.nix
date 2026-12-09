{
  flaxative,
  mkShell,
  runCommand,
  addDriverRunpath,
  cargo,
  cargo-deny,
  clippy,
  curl,
  file,
  git,
  jq,
  rustfmt,
  xdg-utils,
}: let
  cargoConfig = runCommand "flaxative-vendored-cargo.toml" {} ''
    substitute "${flaxative.cargoDeps}/.cargo/config.toml" "$out" \
      --replace-fail 'directory = "cargo-vendor-dir"' 'directory = "${flaxative.cargoDeps}"'
  '';
in
  mkShell {
    name = "flaxative-dev";
    inputsFrom = [flaxative];
    packages = [
      # Use Cargo directly so the shell honors --config with offline vendored sources.
      cargo
      cargo-deny
      clippy
      curl
      file
      git
      jq
      rustfmt
      xdg-utils
    ];
    env =
      flaxative.devEnvironment
      // {
        FLAXATIVE_CARGO_CONFIG = cargoConfig;
      };
    shellHook = ''
      export LD_LIBRARY_PATH="${addDriverRunpath.driverLink}/lib:${flaxative.devLibraryPath}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    '';
  }
