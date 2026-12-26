{
  description = "Saturn, a desktop app and server for coding agent sessions";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      each = f: nixpkgs.lib.genAttrs systems (s: f nixpkgs.legacyPackages.${s});
      linux = f: nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (s: f nixpkgs.legacyPackages.${s});
      # GLib aborts the process when GTK's file chooser finds no GSettings schemas, and NixOS has none in a
      # standard place. The package gets them from wrapGAppsHook3; the dev shell puts these on XDG_DATA_DIRS.
      schemas = pkgs: pkgs.runCommand "saturn-gsettings-schemas" { nativeBuildInputs = [ pkgs.glib ]; } ''
        dir=$out/glib-2.0/schemas
        mkdir -p $dir
        cp ${pkgs.glib.getSchemaPath pkgs.gtk3}/*.xml ${pkgs.glib.getSchemaPath pkgs.gsettings-desktop-schemas}/*.xml $dir/
        glib-compile-schemas $dir
      '';
      mediaPlugins = pkgs: with pkgs.gst_all_1; [ gst-plugins-base gst-plugins-good gst-plugins-bad gst-libav ];
      webkitLibs = pkgs: with pkgs; [ webkitgtk_4_1 gtk3 libsoup_3 glib cairo pango gdk-pixbuf atk ] ++ mediaPlugins pkgs;
      # The versions React Native's gradle/libs.versions.toml asks for; bump them with react-native.
      android = system:
        let
          pkgs = import nixpkgs {
            inherit system;
            config = {
              allowUnfree = true;
              android_sdk.accept_license = true;
            };
          };
          buildTools = "37.0.0";
          sdk = (pkgs.androidenv.composeAndroidPackages {
            platformVersions = [ "37.0" ];
            buildToolsVersions = [ buildTools "36.0.0" ];
            ndkVersions = [ "27.1.12297006" ];
            cmakeVersions = [ "3.22.1" ];
            includeNDK = true;
            includeEmulator = false;
            includeSources = false;
            includeSystemImages = false;
          }).androidsdk;
          home = "${sdk}/libexec/android-sdk";
        in pkgs.mkShell {
          packages = [ pkgs.bun pkgs.nodejs pkgs.jdk21 pkgs.git sdk ];
          ANDROID_HOME = home;
          ANDROID_SDK_ROOT = home;
          JAVA_HOME = pkgs.jdk21.home;
          # The aapt2 that the Android Gradle plugin fetches from Maven is linked for other Linuxes and won't run on NixOS.
          GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${home}/build-tools/${buildTools}/aapt2";
        };
    in {
      # saturnd, the saturn CLI and the desktop host. scripts/install.sh links this, so it outlives a garbage collection.
      packages = linux (pkgs: rec {
        saturn = pkgs.rustPlatform.buildRustPackage {
          pname = "saturn";
          version = "0.1.0";
          src = pkgs.lib.fileset.toSource {
            root = ./.;
            fileset = pkgs.lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./crates ];
          };
          cargoLock.lockFile = ./Cargo.lock;
          nativeBuildInputs = [ pkgs.pkg-config pkgs.wrapGAppsHook3 ];
          # rusqlite builds its own SQLite, but nixpkgs makes libsqlite3-sys link the system one.
          buildInputs = webkitLibs pkgs ++ [ pkgs.gsettings-desktop-schemas pkgs.sqlite ];
          # Snapshots run grim and wf-recorder; ones the user has installed come first.
          preFixup = ''
            gappsWrapperArgs+=(--suffix PATH : ${pkgs.lib.makeBinPath [ pkgs.grim pkgs.slurp pkgs.wf-recorder pkgs.ffmpeg-headless pkgs.pulseaudio pkgs.whisper-cpp ]})
          '';
          # The tests run git, sh and real sockets; run them with cargo test in the dev shell.
          doCheck = false;
        };
        default = saturn;
      });

      devShells = each (pkgs: {
        # nix develop .#mobile: builds the Android app in packages/mobile.
        mobile = android pkgs.stdenv.hostPlatform.system;
        default = pkgs.mkShell {
          packages = [ pkgs.bun pkgs.git pkgs.cargo pkgs.rustc pkgs.rustfmt pkgs.clippy pkgs.rust-analyzer pkgs.pkg-config ]
            ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.grim pkgs.slurp pkgs.wf-recorder pkgs.ffmpeg-headless pkgs.pulseaudio pkgs.whisper-cpp pkgs.xvfb-run pkgs.xwininfo pkgs.xdotool pkgs.python3 pkgs.dbus ];
          # The desktop host (wry/tao) links WebKitGTK and GTK.
          buildInputs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (webkitLibs pkgs);
          # Playwright's own browser downloads don't run on NixOS, so the e2e tests use nixpkgs' build;
          # keep the playwright version in packages/desktop/package.json equal to pkgs.playwright-driver.version.
          shellHook = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
            export GST_PLUGIN_SYSTEM_PATH_1_0=${pkgs.lib.makeSearchPath "lib/gstreamer-1.0" (mediaPlugins pkgs)}:''${GST_PLUGIN_SYSTEM_PATH_1_0:-}
            export XDG_DATA_DIRS=${schemas pkgs}:''${XDG_DATA_DIRS:-/usr/local/share:/usr/share}
            export PLAYWRIGHT_BROWSERS_PATH=${pkgs.playwright-driver.browsers}
            export PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS=1
          '';
        };
      });
    };
}
