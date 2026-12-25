{
  description = "Saturn on gpui, a prototype";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  # gpui 0.3.0 uses a std method that the rustc in nixpkgs does not have as stable yet.
  inputs.rust-overlay.url = "github:oxalica/rust-overlay";
  inputs.rust-overlay.inputs.nixpkgs.follows = "nixpkgs";

  outputs = { nixpkgs, rust-overlay, ... }:
    let
      each = f: nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (s: f (import nixpkgs { system = s; overlays = [ (import rust-overlay) ]; }));
    in {
      devShells = each (pkgs:
        let libs = with pkgs; [ wayland libxkbcommon vulkan-loader fontconfig freetype libxcb libx11 ];
        in {
          default = pkgs.mkShell {
            packages = [ pkgs.rust-bin.beta.latest.default pkgs.pkg-config pkgs.bun ] ++ libs;
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath libs;
          };
        });
    };
}
