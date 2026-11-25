{
  description = "Saturn, a terminal-first workspace for working with coding agents";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      each = f: nixpkgs.lib.genAttrs systems (s: f nixpkgs.legacyPackages.${s});
    in {
      devShells = each (pkgs: {
        default = pkgs.mkShell {
          packages = [ pkgs.nodejs_24 pkgs.pnpm pkgs.python3 pkgs.gnumake pkgs.gcc pkgs.git ]
            ++ pkgs.lib.optional pkgs.stdenv.isLinux pkgs.electron;
          ELECTRON_SKIP_BINARY_DOWNLOAD = "1";
          shellHook = pkgs.lib.optionalString pkgs.stdenv.isLinux ''
            export SATURN_ELECTRON=${pkgs.electron}/bin/electron
          '';
        };
      });
    };
}
