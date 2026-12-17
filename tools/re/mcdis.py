import sys, subprocess
b = open(sys.argv[1], 'rb').read(); base = int(sys.argv[2], 16)
out = subprocess.run(['llvm-mc', '--disassemble', '-triple=aarch64', '-mattr=+v8.5a,+pauth'], input=' '.join('0x%02x' % x for x in b), capture_output=True, text=True).stdout
lines = [l.strip() for l in out.splitlines() if l.strip() and not l.strip().startswith('.')]
for i, l in enumerate(lines): print('%x: %s' % (base + 4 * i, l))
