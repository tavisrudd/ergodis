# FLINT builds for the phasor moment control, from the flake's pinned nixpkgs.
#
# The matched arms link a GMP configured for generic x86-64 without
# `--enable-fat`, so its big-integer routines do not dispatch to assembly
# tuned for the running CPU (Ergodis's big integers are portable Rust built
# for baseline x86-64). GMP keeps its generic x86-64 assembly. MPFR is
# rebuilt against that GMP, and NTL (used only by FLINT's NTL interface) is
# left out so that one GMP is loaded.
#
# - `base`: FLINT without fft_small, linked to the generic GMP;
# - `avx2`: the same FLINT source with `--enable-avx2`, which enables the
#   fft_small number-theoretic transform and its cutoff tables;
# - `fatgmp`: the unmodified nixpkgs FLINT, linked to the nixpkgs GMP built
#   with `--enable-fat` (CPU-dispatched assembly).
{ root, system ? builtins.currentSystem }:
let
  pkgs = (builtins.getFlake "path:${root}/nix").inputs.nixpkgs.legacyPackages.${system};
  gmpGeneric = pkgs.gmp.overrideAttrs (old: {
    pname = "gmp-generic";
    configureFlags = builtins.filter (flag: flag != "--enable-fat") old.configureFlags;
  });
  mpfrGeneric = pkgs.mpfr.override { gmp = gmpGeneric; };
  flintBase = (pkgs.flint.override {
    gmp = gmpGeneric;
    mpfr = mpfrGeneric;
    withNtl = false;
  }).overrideAttrs (old: {
    pname = "flint-base";
    doCheck = false;
  });
in
{
  inherit gmpGeneric;
  gmpGenericDev = gmpGeneric.dev;
  gmpFatDev = pkgs.gmp.dev;
  cc = pkgs.stdenv.cc.out;
  base = flintBase;
  avx2 = flintBase.overrideAttrs (old: {
    pname = "flint-avx2";
    configureFlags = old.configureFlags ++ [ "--enable-avx2" ];
  });
  fatgmp = pkgs.flint;
  gmpFat = pkgs.gmp;
}
