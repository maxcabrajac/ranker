{
	inputs = {
		nixpkgs.url     = "github:nixos/nixpkgs/nixpkgs-unstable";
		flake-utils.url = "github:numtide/flake-utils";
	};

	outputs = { self, nixpkgs, flake-utils }:
		flake-utils.lib.eachDefaultSystem(system:
			let
				pkgs = nixpkgs.legacyPackages.${system};
				lib = nixpkgs.lib;
			in rec {
				packages.default = pkgs.rustPlatform.buildRustPackage {
					pname = "ranker";
					version = "0.0.1";

					src = ./.;
					cargoLock.lockFile = ./Cargo.lock;
				};

				devShells.default = pkgs.mkShell rec {
					nativeBuildInputs = with pkgs; [
						cargo
						rustc
						rustfmt
						clippy
						rust-analyzer
						gdb
						protobuf
					];
				};
			}
		);
}
