#!/usr/bin/env python3
"""Package an existing Dioxus Windows build as a portable ZIP."""

import argparse
import hashlib
from pathlib import Path
import struct
import tomllib
from zipfile import ZIP_DEFLATED, ZipFile


def machine_type(executable):
    with executable.open('rb') as binary:
        header = binary.read(64)
        if len(header) != 64 or header[:2] != b'MZ':
            raise ValueError(f'Invalid DOS header in {executable}')
        binary.seek(struct.unpack_from('<I', header, 60)[0])
        pe = binary.read(6)
        if len(pe) != 6 or pe[:4] != b'PE\0\0':
            raise ValueError(f'Invalid PE header in {executable}')
        return struct.unpack_from('<H', pe, 4)[0]


def main():
    root = Path(__file__).resolve().parents[1]
    architectures = {'x64': 0x8664, 'arm64': 0xAA64, 'x86': 0x014C}
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('architecture', choices=architectures)
    parser.add_argument('bundle', type=Path)
    parser.add_argument('--output', type=Path, default=root / 'dist/windows')
    args = parser.parse_args()

    executable = args.bundle / 'glidesend-app.exe'
    try:
        if machine_type(executable) != architectures[args.architecture]:
            parser.error(f'{executable} does not match {args.architecture}')
    except (OSError, ValueError) as error:
        parser.error(str(error))

    version = tomllib.loads((root / 'Cargo.toml').read_text(encoding='utf-8'))['workspace']['package']['version']
    name = f'glidesend-{version}-windows-{args.architecture}-portable'
    args.output.mkdir(parents=True, exist_ok=True)
    archive = args.output / f'{name}.zip'
    temporary = archive.with_suffix('.zip.tmp')
    try:
        with ZipFile(temporary, 'w', ZIP_DEFLATED) as package:
            for file in sorted(args.bundle.rglob('*')):
                if file.is_file() and file.suffix.lower() != '.pdb':
                    package.write(file, Path(name) / file.relative_to(args.bundle))
            for document in ('LICENSE-APACHE', 'LICENSE-MIT', 'THIRD_PARTY_NOTICES.md'):
                package.write(root / document, Path(name) / document)
        with ZipFile(temporary) as package:
            corrupt_file = package.testzip()
            if corrupt_file:
                raise ValueError(f'ZIP verification failed for {corrupt_file}')
        temporary.replace(archive)
    finally:
        temporary.unlink(missing_ok=True)

    with archive.open('rb') as data:
        checksum = hashlib.file_digest(data, 'sha256').hexdigest()
    archive.with_suffix('.sha256').write_text(f'{checksum}  {archive.name}\n', encoding='ascii')
    print(archive)


if __name__ == '__main__':
    main()
