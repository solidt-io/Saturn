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
      # The daemon embeds package manifests and starter scripts at build time.
      coreFiles = [ ./Cargo.toml ./Cargo.lock ./crates ./packages/rune ./examples/rune ];
      source = pkgs: extra: pkgs.lib.fileset.toSource {
        root = ./.;
        fileset = pkgs.lib.fileset.unions (coreFiles ++ extra);
      };
      # ffplay and the PulseAudio input are absent from ffmpeg-headless.
      nativeTools = pkgs: with pkgs; [ git ripgrep fd fzf bat grim slurp wf-recorder ffmpeg pulseaudio whisper-cpp ];
      nativeLibs = pkgs: with pkgs; [ libxkbcommon wayland vulkan-loader libGL fontconfig dbus libx11 libxcb ];
      nativeNotices = ''
        fonts="$src/prototypes/rune/assets/fonts"
        notices="$out/share/licenses/saturn"
        mkdir -p "$notices/rune"
        install -m444 "$fonts/OFL.txt" "$notices/OFL.txt"
        install -m444 "$fonts/DejaVu-LICENSE.txt" "$notices/DejaVu.txt"
        install -m444 "$fonts/rune/"{LICENSE,THIRD_PARTY_NOTICES.md,FONT_NOTICE.txt,OFL.txt} "$notices/rune/"
      '';
      # The two client lockfiles pin the same Anomaly Rune workspace revision.
      renderer = { "rune-0.0.1" = "sha256-d4IEEqeV/YLBeO5+vKeVbGC9y43D8p8ewZUZsaOS/+U="; };
      # The versions React Native's gradle/libs.versions.toml asks for; bump them with react-native.
      android = system: native:
        let
          pkgs = import nixpkgs {
            inherit system;
            config = {
              allowUnfree = true;
              android_sdk.accept_license = true;
            };
          };
          buildTools = if native then "36.0.0" else "37.0.0";
          nativeNdk = "29.0.14206865";
          nativeGradle = pkgs.gradle-packages.mkGradle {
            version = "9.4.1";
            hash = "sha256-KrKVjyoeURIMMmytbzhRU7sR7pOzwhbF/M6/37t+xss=";
            defaultJava = pkgs.jdk21;
          };
          sdk = (pkgs.androidenv.composeAndroidPackages {
            platformVersions = if native then [ "36" ] else [ "37.0" ];
            buildToolsVersions = [ buildTools ] ++ pkgs.lib.optional (!native) "36.0.0";
            ndkVersions = if native then [ nativeNdk ] else [ "27.1.12297006" ];
            cmakeVersions = pkgs.lib.optional (!native) "3.22.1";
            includeNDK = true;
            includeEmulator = false;
            includeSources = false;
            includeSystemImages = false;
          }).androidsdk;
          home = "${sdk}/libexec/android-sdk";
        in pkgs.mkShell ({
          packages = [ pkgs.jdk21 pkgs.git sdk ] ++
            (if native then [ nativeGradle pkgs.rustup pkgs.python3 ] else [ pkgs.bun pkgs.nodejs ]);
          ANDROID_HOME = home;
          ANDROID_SDK_ROOT = home;
          JAVA_HOME = pkgs.jdk21.home;
          # The aapt2 that the Android Gradle plugin fetches from Maven is linked for other Linuxes and won't run on NixOS.
          GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${home}/build-tools/${buildTools}/aapt2";
        } // pkgs.lib.optionalAttrs native {
          ANDROID_NDK_HOME = "${home}/ndk/${nativeNdk}";
        });
    in {
      # saturnd, the saturn CLI and the desktop host. scripts/install.sh links this, so it outlives a garbage collection.
      packages = linux (pkgs: rec {
        saturn = pkgs.rustPlatform.buildRustPackage {
          pname = "saturn";
          version = "0.1.0";
          src = source pkgs [ ];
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
        saturn-headless = pkgs.rustPlatform.buildRustPackage {
          pname = "saturn-headless";
          version = "0.1.0";
          src = source pkgs [ ];
          cargoLock.lockFile = ./Cargo.lock;
          cargoBuildFlags = [ "--locked" "-p" "saturn-cli" "-p" "saturn-daemon" ];
          nativeBuildInputs = [ pkgs.pkg-config ];
          buildInputs = [ pkgs.sqlite ];
          doCheck = false;
          meta.mainProgram = "saturn";
        };
        saturn-spaces-native = pkgs.rustPlatform.buildRustPackage {
          pname = "saturn-spaces-native";
          version = "0.1.0";
          src = pkgs.lib.fileset.toSource {
            root = ./.;
            fileset = pkgs.lib.fileset.unions [
              ./clients/spaces/Cargo.toml ./clients/spaces/Cargo.lock ./clients/spaces/src
              ./prototypes/rune/assets/fonts
              ./prototypes/rune/src/appearance.rs ./prototypes/rune/src/icons.rs
              ./prototypes/rune/src/style/common.rs ./prototypes/rune/src/chat/markdown.rs
              ./prototypes/rune/src/chat/markdown
              ./prototypes/rune/src/pages/controls.rs
              ./prototypes/rune/src/pages/docs.rs ./prototypes/rune/src/pages/docs
              ./prototypes/rune/src/pages/spaces/issues.rs ./prototypes/rune/src/pages/spaces/issues
            ];
          };
          cargoRoot = "clients/spaces";
          buildAndTestSubdir = "clients/spaces";
          cargoLock = {
            lockFile = ./clients/spaces/Cargo.lock;
            outputHashes = renderer;
          };
          cargoBuildFlags = [ "--locked" "--bin" "saturn-spaces-desktop" ];
          nativeBuildInputs = [ pkgs.pkg-config pkgs.makeWrapper ];
          postInstall = nativeNotices + ''
            wrapProgram "$out/bin/saturn-spaces-desktop" \
              --suffix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath (nativeLibs pkgs)}
          '';
          doCheck = false;
          meta.mainProgram = "saturn-spaces-desktop";
        };
        saturn-native = pkgs.rustPlatform.buildRustPackage {
          pname = "saturn-native";
          version = "0.1.0";
          src = source pkgs [
            ./clients/design/Cargo.toml ./clients/design/src
            ./prototypes/rune/Cargo.toml ./prototypes/rune/Cargo.lock
            ./prototypes/artifacts/index.html
            ./prototypes/rune/assets ./prototypes/rune/examples ./prototypes/rune/extensions
            ./prototypes/rune/src ./prototypes/rune/lab/src ./prototypes/rune/ui.rn
          ];
          cargoRoot = "prototypes/rune";
          buildAndTestSubdir = "prototypes/rune";
          cargoLock = {
            lockFile = ./prototypes/rune/Cargo.lock;
            outputHashes = renderer;
          };
          cargoBuildFlags = [ "--locked" "--bin" "saturn-rune-demo" ];
          nativeBuildInputs = [ pkgs.pkg-config pkgs.makeWrapper ];
          buildInputs = [ pkgs.sqlite pkgs.libghostty-vt ];
          postInstall = nativeNotices + ''
            mv "$out/bin/saturn-rune-demo" "$out/bin/saturn-rune"
            cp ${saturn-headless}/bin/{saturn,saturnd} "$out/bin/"
            ln -s ${saturn-spaces-native}/bin/saturn-spaces-desktop "$out/bin/"
            wrapProgram "$out/bin/saturnd" \
              --suffix PATH : ${pkgs.lib.makeBinPath [ pkgs.git pkgs.ripgrep pkgs.fd pkgs.ffmpeg-headless pkgs.whisper-cpp ]}
            wrapProgram "$out/bin/saturn-rune" \
              --suffix PATH : ${pkgs.lib.makeBinPath (nativeTools pkgs)} \
              --suffix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath (nativeLibs pkgs ++ [ pkgs.libghostty-vt ])}
          '';
          doCheck = false;
          meta.mainProgram = "saturn";
        };
        default = saturn;
      });

      devShells = each (pkgs: {
        # nix develop .#mobile: builds the Android app in packages/mobile.
        mobile = android pkgs.stdenv.hostPlatform.system false;
        rune-android = android pkgs.stdenv.hostPlatform.system true;
        native = pkgs.mkShell {
          packages = with pkgs; [
            git cargo rustc rustfmt clippy rust-analyzer pkg-config
            (python3.withPackages (p: [ p.websockets p.pillow ] ++ pkgs.lib.optional pkgs.stdenv.hostPlatform.isLinux p.python-xlib))
          ] ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux
            ([ xvfb-run xwininfo xdotool imagemagick dbus ] ++ nativeTools pkgs);
          buildInputs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.libghostty-vt pkgs.sqlite ];
          shellHook = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
            export LD_LIBRARY_PATH=${pkgs.lib.makeLibraryPath (nativeLibs pkgs ++ [ pkgs.libghostty-vt ])}:''${LD_LIBRARY_PATH:-}
          '';
        };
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
