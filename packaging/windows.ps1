# Ejecutar con Rust estable para MSVC en Windows x64.
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $features = 'spcdeck/audio,spcdeck/midi,spcdeck-gui/midi'
    cargo test --locked --workspace --no-default-features --features $features
    if ($LASTEXITCODE) { throw 'Fallaron las pruebas' }
    cargo build --release --locked --workspace --no-default-features --features $features
    if ($LASTEXITCODE) { throw 'Falló la compilación' }
    $path = 'dist/SPC-Deck-0.5.0-win64'
    New-Item -ItemType Directory -Force -Path $path | Out-Null
    Copy-Item -Path target/release/spcdeck.exe,target/release/spcdeck-gui.exe,LICENSE,apps/spcdeck-gui/assets/FONT-LICENSE.txt,docs/GUIA-0.5.0.md -Destination $path
    & "$path/spcdeck.exe" --version
    if ($LASTEXITCODE) { throw 'No se pudo ejecutar spcdeck' }
    Compress-Archive -Path "$path/*" -DestinationPath "$path.zip" -Force
} finally {
    Pop-Location
}
