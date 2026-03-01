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
			];

			perSystem = { system, pkgs, lib, ... }:
				let
					cargoNix = inputs.crate2nix.tools.${system}.generatedCargoNix {
						name = "cargoNix";
						src = ./.;
					};

					builder = pkgs.callPackage "${cargoNix}/default.nix" {
						defaultCrateOverrides = pkgs.defaultCrateOverrides // {
							ranker_protos = _: { buildInputs = [ pkgs.protobuf ]; };
						};
					};

					binaries = lib.mapAttrs (_: b: b.build) builder.workspaceMembers;
				in {
					checks = lib.mapAttrs (_: b: b.override { runTests = true; }) binaries;

					packages = binaries // {
						inherit cargoNix;
					};

 					devShells.default = pkgs.mkShell {
 						nativeBuildInputs = with pkgs; [
 							cargo
 							cargo-expand
 							rustc
 							rustfmt
 							clippy
 							rust-analyzer

							# deps
 							protobuf

							pkg-config
 							gtk4
 							gtk4-layer-shell
							# graphene
							# gdk-pixbuf
 						];
 					};
				};
		};
}
