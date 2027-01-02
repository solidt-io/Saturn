{
  description = "Saturn, a TypeScript/Bun + Electron workspace for coding agent sessions";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      each = f: nixpkgs.lib.genAttrs systems (s: f nixpkgs.legacyPackages.${s});
    in
    {
      devShells = each (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            bun
            nodejs_24
            electron
            git
            ripgrep
            fd
            ffmpeg
          ] ++ pkgs.lib.optionals pkgs.stdenv.isLinux [
            grim
            slurp
            wf-recorder
            wl-clipboard
            pulseaudio
          ];
          shellHook = ''
            unset ELECTRON_RUN_AS_NODE
          '';
        };
      });

      packages = each (pkgs:
        let
          runtimeDeps = with pkgs; [ bun electron git ripgrep fd ffmpeg ]
            ++ pkgs.lib.optionals pkgs.stdenv.isLinux [ grim slurp wf-recorder wl-clipboard ];
          saturn = pkgs.stdenvNoCC.mkDerivation {
            pname = "saturn";
            version = "0.1.0";
            src = ./.;
            nativeBuildInputs = [ pkgs.makeWrapper ];
            dontBuild = true;
            installPhase = ''
              mkdir -p $out/share/saturn $out/bin
              cp -r package.json bun.lock tsconfig.base.json packages $out/share/saturn/

              makeWrapper ${pkgs.bun}/bin/bun $out/bin/saturnd \
                --add-flags "$out/share/saturn/packages/daemon/src/main.ts" \
                --prefix PATH : ${pkgs.lib.makeBinPath runtimeDeps}

              makeWrapper ${pkgs.bun}/bin/bun $out/bin/saturn \
                --add-flags "$out/share/saturn/packages/cli/src/main.ts" \
                --prefix PATH : ${pkgs.lib.makeBinPath runtimeDeps}

              makeWrapper ${pkgs.electron}/bin/electron $out/bin/saturn-desktop \
                --unset ELECTRON_RUN_AS_NODE \
                --add-flags "$out/share/saturn/packages/desktop/dist-electron/main.cjs" \
                --prefix PATH : ${pkgs.lib.makeBinPath runtimeDeps}
            '';
          };
        in
        {
          default = saturn;
          saturn = saturn;
        });
    };
}
