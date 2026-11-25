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
        # GLib aborts the process when GTK's file chooser finds no GSettings schemas, and NixOS has none in a
        # standard place; nixpkgs' own apps get them from wrapGAppsHook. XDG_DATA_DIRS gets $out/schemas.
        nativeBuildInputs = [ pkgs.glib ];
        postBuild = ''
          dir=$out/schemas/glib-2.0/schemas
          mkdir -p $dir
          cp ${pkgs.glib.getSchemaPath pkgs.gtk3}/*.xml ${pkgs.glib.getSchemaPath pkgs.gsettings-desktop-schemas}/*.xml $dir/
          glib-compile-schemas $dir
        '';
      };
    in {
      # scripts/install.sh links this, so the libraries the installed app loads outlive a garbage collection.
      packages = linux (pkgs: { webview-libs = webviewLibs pkgs; });

      devShells = each (pkgs: {
        default = pkgs.mkShell {
          packages = [ pkgs.bun pkgs.git pkgs.cargo pkgs.rustc pkgs.rustfmt pkgs.clippy pkgs.rust-analyzer pkgs.pkg-config ];
          # The Rust desktop shell (wry/tao) links WebKitGTK and GTK at build time.
          buildInputs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (with pkgs; [ webkitgtk_4_1 gtk3 libsoup_3 glib cairo pango gdk-pixbuf atk openssl xdotool ]);
          # Electrobun's prebuilt webview host loads these at runtime (needs nix-ld for the binaries themselves).
          # Playwright's own browser downloads don't run on NixOS, so the e2e tests use nixpkgs' build;
          # keep the playwright version in packages/desktop/package.json equal to pkgs.playwright-driver.version.
          shellHook = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
            export LD_LIBRARY_PATH=${webviewLibs pkgs}/lib''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
            export XDG_DATA_DIRS=${webviewLibs pkgs}/schemas:''${XDG_DATA_DIRS:-/usr/local/share:/usr/share}
            export PLAYWRIGHT_BROWSERS_PATH=${pkgs.playwright-driver.browsers}
            export PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS=1
          '';
        };
      });
    };
}
