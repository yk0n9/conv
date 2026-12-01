[unix]
build:
    cargo build --release

[windows]
[script("powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File")]
[extension(".ps1")]
build:
    $ErrorActionPreference = 'Stop'
    $target = $env:CARGO_BUILD_TARGET
    if (!$target) {
        $hostLine = rustc -vV | Where-Object { $_.StartsWith('host: ') } | Select-Object -First 1
        if ($LASTEXITCODE -ne 0 -or !$hostLine) {
            throw 'Could not determine the Rust host target.'
        }
        $target = $hostLine.Substring(6)
    }

    if ($target -match '-windows-gnu$') {
        if (!$env:w32threads) {
            $env:w32threads = 'no'
        }

        $bindgenVariable = "BINDGEN_EXTRA_CLANG_ARGS_$target"
        $alternateVariable = 'BINDGEN_EXTRA_CLANG_ARGS_' + $target.Replace('-', '_')
        if (![Environment]::GetEnvironmentVariable($bindgenVariable) -and
            ![Environment]::GetEnvironmentVariable($alternateVariable) -and
            !$env:BINDGEN_EXTRA_CLANG_ARGS) {
            $gcc = Get-Command gcc.exe -ErrorAction SilentlyContinue
            if (!$gcc) {
                throw 'MinGW-w64 GCC was not found in PATH. Install it or set BINDGEN_EXTRA_CLANG_ARGS for your toolchain.'
            }
            $runtime = & $gcc.Source '-print-file-name=libmingwex.a'
            if ($LASTEXITCODE -ne 0 -or !$runtime -or !(Test-Path -LiteralPath $runtime -PathType Leaf)) {
                throw 'Could not locate the MinGW-w64 runtime through GCC.'
            }
            $runtime = (Resolve-Path -LiteralPath $runtime).Path
            $include = Join-Path (Split-Path (Split-Path $runtime -Parent) -Parent) 'include'
            if (!(Test-Path -LiteralPath (Join-Path $include 'errno.h') -PathType Leaf)) {
                throw "MinGW-w64 headers were not found in $include. Set BINDGEN_EXTRA_CLANG_ARGS if your headers are elsewhere."
            }

            $clangArgs = "--target=$target -isystem `"$($include.Replace('\', '/'))`""
            if ($target -match '^(x86_64|i[3-6]86)-') {
                # FFmpeg does not expose AMX intrinsics in its API. Bindgen 0.73
                # emits an invalid packed/aligned Rust type for Clang's AMX headers.
                $clangArgs += ' -D__AMXINTRIN_H -D__AMX_FP16INTRIN_H -D__AMX_COMPLEXINTRIN_H'
                $clangArgs += ' -D__AMXFP8INTRIN_H -D__AMXMOVRSINTRIN_H -D__AMX_AVX512INTRIN_H'
            }
            [Environment]::SetEnvironmentVariable($bindgenVariable, $clangArgs, 'Process')
        }
    }

    cargo build --release
    exit $LASTEXITCODE
