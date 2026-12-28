#!/usr/bin/env python3
"""Writes src/shape_steps/table.rs: what each character is to the syllable rules of the Khmer,
Myanmar and Universal shapers, the order class of its marks and its split forms.

usage: gen_shaper_table.py UCD_DIR MS_USE_DIR > src/shape_steps/table.rs

UCD_DIR holds IndicSyllabicCategory.txt, IndicPositionalCategory.txt and
DerivedGeneralCategory.txt. MS_USE_DIR holds the two `-Additional.txt` override files of the
Universal Shaping Engine (scripts/ms-use of HarfBuzz or rustybuzz)."""
import sys, unicodedata

def read(path):
    out = {}
    for line in open(path, encoding='utf-8'):
        line = line.split('#')[0].strip()
        if not line:
            continue
        cps, value = [p.strip() for p in line.split(';')[:2]]
        a, _, b = cps.partition('..')
        for u in range(int(a, 16), int(b or a, 16) + 1):
            out[u] = value
    return out

ucd, ms = sys.argv[1], sys.argv[2]
isc = read(ucd + '/IndicSyllabicCategory.txt')
ipc = read(ucd + '/IndicPositionalCategory.txt')
gc = read(ucd + '/DerivedGeneralCategory.txt')
isc.update(read(ms + '/IndicSyllabicCategory-Additional.txt'))
ipc.update(read(ms + '/IndicPositionalCategory-Additional.txt'))
# Letters of joined scripts are bases, though no Indic category says so.
joined = set()
for line in open(ucd + '/ArabicShaping.txt', encoding='utf-8'):
    parts = [p.strip() for p in line.split('#')[0].split(';')]
    if len(parts) > 2 and parts[2] in ('C', 'D', 'L', 'R'):
        joined.add(int(parts[0], 16))

def side(pos):
    if pos.startswith('Left') or 'Left' in pos and pos != 'Top_And_Left':
        return 'pre'
    if pos in ('Top', 'Top_And_Bottom', 'Top_And_Bottom_And_Right', 'Top_And_Right'):
        return 'abv'
    if pos in ('Bottom', 'Overstruck', 'Bottom_And_Right'):
        return 'blw'
    if pos == 'Top_And_Left':
        return 'pre'
    return 'pst'

def use(u):
    s, g, p = isc.get(u, 'Other'), gc.get(u, 'Cn'), ipc.get(u, 'NA')
    where = side(p)
    if u == 0x200C: return 'Z'
    if u == 0xAAB4: return '1'
    if u in (0x1BF2, 0x1BF3): return 'I'
    if u in (0x200D, 0x34F) or 0xFE00 <= u <= 0xFE0F or 0x180B <= u <= 0x180F: return 'C'
    if 0x2060 <= u <= 0x2064: return 'W'
    if u in (0x2012, 0x2013, 0x2014, 0x2015, 0x2022, 0x25FB, 0x25FC, 0x25FD, 0x25FE): return 'G'
    # As HarfBuzz treats these Grantha and Tirhuta marks, found by shaping with it.
    if u in (0x11300, 0x11301, 0x114BF, 0x114C0) or 0x11366 <= u <= 0x11374: return '7'
    if s == 'Other' and g in ('Mn', 'Mc') and u in ipc: s = 'Vowel_Dependent'
    if s in ('Number', 'Consonant', 'Consonant_Head_Letter', 'Tone_Letter', 'Vowel_Independent'): return 'B'
    if g == 'Lo' and s in ('Avagraha', 'Bindu', 'Consonant_Final', 'Consonant_Medial', 'Consonant_Subjoined', 'Vowel', 'Vowel_Dependent'): return 'B'
    if u in joined or g == 'Nd' and s == 'Other': return 'B'
    if s == 'Brahmi_Joining_Number': return 'N'
    if s == 'Consonant_Placeholder': return 'G'
    if s in ('Consonant_Final', 'Consonant_Succeeding_Repha'): return {'abv': 'f', 'blw': 'g'}.get(where, 'h')
    if s in ('Syllable_Modifier', 'Consonant_Final_Modifier'): return {'abv': 'y', 'blw': 'Y'}.get(where, 'z')
    if s in ('Consonant_Medial', 'Consonant_Initial_Postfixed'): return {'abv': 'a', 'blw': 'b', 'pre': 'd'}.get(where, 'c')
    if s in ('Nukta', 'Gemination_Mark', 'Consonant_Killer'): return 'm' if where == 'abv' else 'M'
    if s == 'Consonant_Subjoined': return 'S'
    if s == 'Consonant_With_Stacker': return 's'
    if s == 'Number_Joiner': return 'n'
    if u == 0x0DCA: return 'v'
    if u == 0x1A60: return 'k'
    if s == 'Virama': return 'H'
    if s == 'Invisible_Stacker': return 'I'
    if s in ('Consonant_Preceding_Repha', 'Consonant_Prefixed'): return 'R'
    if s == 'Symbol_Modifier': return 'X' if where == 'blw' else 'x'
    if s in ('Pure_Killer', 'Vowel', 'Vowel_Dependent'): return {'abv': '1', 'blw': '2', 'pre': '4'}.get(where, '3')
    if s in ('Tone_Mark', 'Cantillation_Mark', 'Register_Shifter', 'Visarga', 'Bindu'): return {'abv': '5', 'blw': '6', 'pre': '8'}.get(where, '7')
    return 'O'

def khmer(u):
    if u == 0x200C: return 'z'
    if u == 0x200D: return 'j'
    if u == 0x25CC: return 'D'
    if u in (0xA0, 0xD7, 0x2D) or 0x2010 <= u <= 0x2015 or 0x30 <= u <= 0x39 or 0x17E0 <= u <= 0x17E9: return 'P'
    if u == 0x179A: return 'r'
    if u == 0x17D9: return 'P'
    if 0x1780 <= u <= 0x17A2: return 'C'
    if 0x17A3 <= u <= 0x17B3: return 'V'
    if u == 0x17D2: return 'H'
    for letter, set_ in (('4', (0x17C1, 0x17C2, 0x17C3)), ('2', (0x17BB, 0x17BC, 0x17BD)), ('1', (0x17B7, 0x17B8, 0x17B9, 0x17BA, 0x17BE)),
                         ('3', (0x17B6, 0x17BF, 0x17C0, 0x17C4, 0x17C5)), ('R', (0x17C9, 0x17CA, 0x17CC)),
                         ('X', (0x17C6, 0x17CB, 0x17CD, 0x17CE, 0x17CF, 0x17D0, 0x17D1)), ('Y', (0x17C7, 0x17C8, 0x17D3, 0x17DD))):
        if u in set_: return letter
    return 'O'

def myanmar(u):
    if u == 0x200C: return 'z'
    if u == 0x200D: return 'j'
    if u == 0x25CC: return 'D'
    if 0xFE00 <= u <= 0xFE0F: return 'v'
    if u in (0x1004, 0x101B, 0x105A): return 'r'
    fixed = {0x1032: 'A', 0x1036: 'A', 0x1037: 'b', 0x1038: 'S', 0x1039: 'H', 0x103A: 'a', 0x103B: 'y', 0x103C: 'm', 0x103D: 'w',
             0x103E: 'h', 0x103F: 'C', 0x104A: 'G', 0x104B: 'G', 0x104E: 'C', 0x105E: 'y', 0x105F: 'y', 0x1060: 'l', 0x1082: 'w',
             0x108F: 'S', 0x109A: 'S', 0x109B: 'S', 0x109C: 'S', 0xAA74: 'C', 0xAA75: 'C', 0xAA76: 'C'}
    if u in fixed: return fixed[u]
    if u in (0x1063, 0x1064) or 0x1069 <= u <= 0x106D: return 't'
    if 0x1087 <= u <= 0x108D: return 'S'
    s, p = isc.get(u, 'Other'), ipc.get(u, 'NA')
    if u in (0xA0, 0xD7, 0x2D) or 0x2010 <= u <= 0x2015 or s in ('Number', 'Consonant_Placeholder') and u > 0x39 or 0x30 <= u <= 0x39: return 'G'
    if s == 'Consonant': return 'C'
    if s == 'Vowel_Independent': return 'I'
    if s in ('Vowel_Dependent', 'Vowel'): return {'abv': '1', 'blw': '2', 'pre': '4'}.get(side(p), '3')
    if s == 'Tone_Mark': return 'S'
    if s == 'Consonant_With_Stacker': return 's'
    return 'O'

MYANMAR = [(0x1000, 0x109F), (0xA9E0, 0xA9FF), (0xAA60, 0xAA7F)]
def blocks(u):
    return 'khmer' if 0x1780 <= u <= 0x17FF else 'myanmar' if any(a <= u <= b for a, b in MYANMAR) else 'use'

# Hieroglyphs are left out.
limit = [u for u in range(0x20000) if not 0x13000 <= u <= 0x143FF]
classes = {}
for u in limit:
    k = blocks(u)
    c = khmer(u) if k == 'khmer' else myanmar(u) if k == 'myanmar' else use(u)
    classes[u] = c

def ranges(pairs):
    out = []
    for u, v in pairs:
        if out and out[-1][1] == u - 1 and out[-1][2] == v:
            out[-1][1] = u
        else:
            out.append([u, u, v])
    return out

cat = ranges((u, c) for u, c in sorted(classes.items()) if c != 'O')
marks = ranges((u, 1) for u in limit if u >= 0x300 and gc.get(u) == 'Mn')
all_marks = ranges((u, 1) for u in limit if gc.get(u, '').startswith('M'))

# Canonical combining classes, with the changes shapers make to them.
def ccc(u):
    if u in (0x1A60, 0x0FC6): return 254
    if u == 0x0F39: return 127
    c = unicodedata.combining(chr(u))
    return {130: 132, 132: 131}.get(c, c)
order = ranges((u, ccc(u)) for u in limit if ccc(u))

split = []
for u in limit:
    d = unicodedata.decomposition(chr(u))
    if not d or d.startswith('<') or u < 0x900:
        continue
    parts = [int(p, 16) for p in d.split()]
    if len(parts) == 2 and (unicodedata.category(chr(parts[0])).startswith('M') or unicodedata.normalize('NFC', chr(u)) != chr(u)) and classes.get(parts[1], 'O') != 'O' and not 0x3040 <= u <= 0x30FF:
        split.append((u, parts[0], parts[1]))
split += [(u, 0x17C1, u) for u in (0x17BE, 0x17BF, 0x17C0, 0x17C4, 0x17C5)]

compose = []
for u in limit:
    d = unicodedata.decomposition(chr(u))
    if not d or d.startswith('<') or u < 0x900:
        continue
    parts = [int(p, 16) for p in d.split()]
    if len(parts) == 2 and not unicodedata.category(chr(parts[0])).startswith('M') and unicodedata.normalize('NFC', chr(u)) == chr(u) and unicodedata.category(chr(parts[1])).startswith('M') and classes.get(parts[1], 'O') != 'O' and classes.get(u, 'O') != 'O':
        compose.append((u, parts[0], parts[1]))

def rows(items, per):
    return '\n'.join('    ' + ' '.join(items[i:i + per]) for i in range(0, len(items), per))

print('//! Made by `scripts/gen_shaper_table.py`; do not edit. Derived from the Unicode Character')
print('//! Database (Copyright Unicode, Inc., Unicode License v3) and the override files of the')
print('//! Universal Shaping Engine (Copyright Microsoft, MIT).')
print()
print('/// Ranges of characters and their class for the syllable rules.')
print('pub const CLASS: &[(u32, u32, u8)] = &[')
print(rows([f"(0x{a:04X}, 0x{b:04X}, b'{v}')," for a, b, v in cat], 4))
print('];\n')
print('/// Marks that take no width of their own (general category Mn).')
print('pub const NONSPACING: &[(u32, u32)] = &[')
print(rows([f'(0x{a:04X}, 0x{b:04X}),' for a, b, _ in marks], 6))
print('];\n')
print('/// All marks, spacing ones too.')
print('pub const MARKS: &[(u32, u32)] = &[')
print(rows([f'(0x{a:04X}, 0x{b:04X}),' for a, b, _ in all_marks], 6))
print('];\n')
print('/// The order class of marks.')
print('pub const ORDER: &[(u32, u32, u8)] = &[')
print(rows([f'(0x{a:04X}, 0x{b:04X}, {v}),' for a, b, v in order], 4))
print('];\n')
print('/// Signs that are taken apart into two.')
print('pub const SPLIT: &[(u32, u32, u32)] = &[')
print(rows([f'(0x{a:04X}, 0x{b:04X}, 0x{c:04X}),' for a, b, c in split], 4))
print('];')
print('\n/// Pairs a shaper puts together into one character.')
print('pub const COMPOSE: &[(u32, u32, u32)] = &[')
print(rows([f'(0x{a:04X}, 0x{b:04X}, 0x{c:04X}),' for a, b, c in compose], 4))
print('];')
