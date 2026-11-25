{
  description = "Saturn, a terminal-first workspace for working with coding agents";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      each = f: nixpkgs.lib.genAttrs systems (s: f nixpkgs.legacyPackages.${s});
      linux = f: nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (s: f nixpkgs.legacyPackages.${s});
      webviewLibs = pkgs: pkgs.symlinkJoin {
        name = "saturn-webview-libs";
        # Everything libNativeWrapper.so links against directly (readelf -d), not just WebKitGTK.
        paths = with pkgs; [ webkitgtk_4_1 libsoup_3 libayatana-appindicator gtk3 glib.out cairo gdk-pixbuf stdenv.cc.cc.lib ];
      };
    in {
      # scripts/install.sh links this, so the libraries the installed app loads outlive a garbage collection.
      packages = linux (pkgs: { webview-libs = webviewLibs pkgs; });


      devShells = each (pkgs: {
        default = pkgs.mkShell {
          packages = [ pkgs.bun pkgs.git ];
          # Electrobun's prebuilt webview host loads these at runtime (needs nix-ld for the binaries themselves).
          # Playwright's own browser downloads don't run on NixOS, so the e2e tests use nixpkgs' build;
          # keep the playwright version in packages/desktop/package.json equal to pkgs.playwright-driver.version.
          shellHook = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
            export LD_LIBRARY_PATH=${webviewLibs pkgs}/lib''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
            export PLAYWRIGHT_BROWSERS_PATH=${pkgs.playwright-driver.browsers}
            export PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS=1
          '';
        };
      });
    };
}
