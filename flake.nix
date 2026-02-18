{
	description = "Rust-Nix";

	inputs = {
		nixpkgs.url = "github:nixos/nixpkgs/nixpkgs-unstable";
		flake-parts = {
			url = "github:hercules-ci/flake-parts";
			inputs.nixpkgs-lib.follows = "nixpkgs";
		};

		crate2nix.url = "github:nix-community/crate2nix";
	};

	nixConfig = {
		allow-import-from-derivation = true;
	};

	outputs = { flake-parts, ... } @ inputs: flake-parts.lib.mkFlake { inherit inputs; } {
			systems = [
				"x86_64-linux"
				"aarch64-linux"
				"x86_64-darwin"
				"aarch64-darwin"
			];

			perSystem = { system, pkgs, ... }:
				let
					cargoNix = inputs.crate2nix.tools.${system}.generatedCargoNix {
						name = "ranker";
						src = ./.;
					};

					builder = pkgs.callPackage "${cargoNix}/default.nix" {
						buildRustCrateForPkgs = pkgs: pkgs.buildRustCrate.override {
							defaultCrateOverrides = pkgs.defaultCrateOverrides // {
								ranker = _: { buildInputs = [ pkgs.protobuf ]; };
							};
						};
					};
				in rec {
					checks = {
						rustnix = builder.rootCrate.build.override {
							runTests = true;
						};
					};

					packages = {
						inherit cargoNix builder;
						rustnix = builder.rootCrate.build;
						default = packages.rustnix;

						inherit (pkgs) rust-toolchain;
					};

 					devShells.default = pkgs.mkShell {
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
				};
		};
}
