#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixedFileInfo {
    pub struc_version: u32,
    pub file_version_ms: u32,
    pub file_version_ls: u32,
    pub product_version_ms: u32,
    pub product_version_ls: u32,
    pub file_flags_mask: u32,
    pub file_flags: u32,
    pub file_os: u32,
    pub file_type: u32,
    pub file_subtype: u32,
    pub file_date_ms: u32,
    pub file_date_ls: u32,
}

pub struct VersionInfoRef<'a> {
    pub(crate) bytes: &'a [u8],
    fixed: Option<FixedFileInfo>,
    string_tables: &'a [u8],
    translation: &'a [u8],
}

impl<'a> VersionInfoRef<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let root = parse_node(bytes, false)?;
        if !key_eq(root.key, "VS_VERSION_INFO") {
            return None;
        }

        let fixed = if root.value.is_empty() {
            None
        } else {
            if read_u32(root.value, 0)? != 0xFEEF_04BD {
                return None;
            }
            Some(FixedFileInfo {
                struc_version: read_u32(root.value, 4)?,
                file_version_ms: read_u32(root.value, 8)?,
                file_version_ls: read_u32(root.value, 12)?,
                product_version_ms: read_u32(root.value, 16)?,
                product_version_ls: read_u32(root.value, 20)?,
                file_flags_mask: read_u32(root.value, 24)?,
                file_flags: read_u32(root.value, 28)?,
                file_os: read_u32(root.value, 32)?,
                file_type: read_u32(root.value, 36)?,
                file_subtype: read_u32(root.value, 40)?,
                file_date_ms: read_u32(root.value, 44)?,
                file_date_ls: read_u32(root.value, 48)?,
            })
        };

        let mut string_tables: &'a [u8] = &[];
        let mut translation: &'a [u8] = &[];
        for node in nodes(root.children, false) {
            if key_eq(node.key, "StringFileInfo") {
                string_tables = node.children;
            } else if key_eq(node.key, "VarFileInfo") {
                for var in nodes(node.children, false) {
                    if key_eq(var.key, "Translation") {
                        translation = var.value;
                    }
                }
            }
        }

        Some(Self {
            bytes,
            fixed,
            string_tables,
            translation,
        })
    }

    pub fn fixed(&self) -> Option<FixedFileInfo> {
        self.fixed
    }

    pub fn file_version(&self) -> Option<(u16, u16, u16, u16)> {
        let fixed = self.fixed?;
        Some(version_parts(fixed.file_version_ms, fixed.file_version_ls))
    }

    pub fn product_version(&self) -> Option<(u16, u16, u16, u16)> {
        let fixed = self.fixed?;
        Some(version_parts(
            fixed.product_version_ms,
            fixed.product_version_ls,
        ))
    }

    pub fn string(&self, name: &str) -> Option<String> {
        nodes(self.string_tables, false).find_map(|table| lookup_string(table.children, name))
    }

    pub fn string_in(&self, table: &str, name: &str) -> Option<String> {
        nodes(self.string_tables, false)
            .filter(|t| key_eq_ignore_case(t.key, table))
            .find_map(|t| lookup_string(t.children, name))
    }

    pub fn translations(&self) -> impl Iterator<Item = (u16, u16)> + use<'a> {
        self.translation.as_chunks::<4>().0.iter().map(|pair| {
            let value = u32::from_le_bytes(*pair);
            (value as u16, (value >> 16) as u16)
        })
    }
}

fn version_parts(ms: u32, ls: u32) -> (u16, u16, u16, u16) {
    ((ms >> 16) as u16, ms as u16, (ls >> 16) as u16, ls as u16)
}

fn lookup_string(children: &[u8], name: &str) -> Option<String> {
    nodes(children, true).find_map(|string| {
        if key_eq(string.key, name) {
            decode_utf16(string.value)
        } else {
            None
        }
    })
}

struct Node<'a> {
    key: &'a [u8],
    value: &'a [u8],
    children: &'a [u8],
}

// Every member of a version-resource node is aligned to a 32-bit boundary
// relative to the start of the resource. `value_in_words`: String nodes
// report wValueLength in UTF-16 units, everything else in bytes.
fn parse_node(bytes: &[u8], value_in_words: bool) -> Option<Node<'_>> {
    let len = read_u16(bytes, 0)? as usize;
    let value_len = read_u16(bytes, 2)? as usize;
    let bytes = bytes.get(..len)?;

    let mut key_end = 6;
    while read_u16(bytes, key_end)? != 0 {
        key_end += 2;
    }
    let key = bytes.get(6..key_end)?;

    let value_start = align4(key_end + 2);
    let value_len = if value_in_words {
        value_len.checked_mul(2)?
    } else {
        value_len
    };
    let value = bytes.get(value_start..value_start + value_len)?;
    let children = bytes.get(align4(value_start + value_len)..)?;

    Some(Node {
        key,
        value,
        children,
    })
}

fn nodes(mut bytes: &[u8], value_in_words: bool) -> impl Iterator<Item = Node<'_>> {
    std::iter::from_fn(move || {
        let len = read_u16(bytes, 0)? as usize;
        let node = parse_node(bytes, value_in_words)?;
        // The last node may end without trailing padding inside its parent.
        let next = align4(len).min(bytes.len());
        bytes = &bytes[next..];
        Some(node)
    })
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let bytes = bytes.get(offset..offset + 2)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let bytes = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn align4(offset: usize) -> usize {
    offset.next_multiple_of(4)
}

fn utf16_units(bytes: &[u8]) -> impl Iterator<Item = u16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
}

fn key_eq(key: &[u8], expected: &str) -> bool {
    utf16_units(key).eq(expected.encode_utf16())
}

fn key_eq_ignore_case(key: &[u8], expected: &str) -> bool {
    fn lower(unit: u16) -> u16 {
        if unit < 128 {
            (unit as u8).to_ascii_lowercase() as u16
        } else {
            unit
        }
    }
    utf16_units(key)
        .map(lower)
        .eq(expected.encode_utf16().map(lower))
}

fn decode_utf16(bytes: &[u8]) -> Option<String> {
    let units: Vec<u16> = utf16_units(bytes).collect();
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    String::from_utf16(&units[..end]).ok()
}
