//! The deterministic Bill of Materials (HM-86 slice b): the flat .pkg's
//! `Bom` member, written in Rust over the format the `mkbom`/`lsbom`
//! tooling and `bomutils` reverse-engineered (`BOMStore` header, the
//! vars region, the block table and free list, the `BomInfo`/`Paths`/
//! `HLIndex`/`VIndex`/`Size64` vars, leaf `BOMPaths` blocks of 256
//! entries). Identical trees yield identical bytes: the walk is sorted,
//! the ids ride a breadth-first pass with per-parent sorted children,
//! the timestamps and ownership are fixed by the spec.
//!
//! Plan pin, quoted verbatim from `milestones/HM-86.md`:
//!
//! > **A2** "A flat .pkg built in Rust is accepted by pkgutil
//! > --check-signature and installer (T3)."
//!
//! The T2 pins prove the parse-back exact; the pkgutil acceptance is
//! the macOS T3 lane.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::{DistError, DistResult};
use crate::zip::crc32;

/// The record kinds the Bom carries (the `TYPE_FILE`/`TYPE_DIR`/
/// `TYPE_LINK` numbering the format defines).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BomRecordKind {
    /// A regular file (type 1).
    File,
    /// A directory (type 2).
    Directory,
    /// A symlink (type 3).
    Link,
}

impl BomRecordKind {
    /// The format's type number.
    #[must_use]
    pub fn number(self) -> u8 {
        match self {
            Self::File => 1,
            Self::Directory => 2,
            Self::Link => 3,
        }
    }

    /// The type number's kind.
    #[must_use]
    pub fn from_number(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::File),
            2 => Some(Self::Directory),
            3 => Some(Self::Link),
            _ => None,
        }
    }
}

/// One path record the Bom parse-back carries: the `./`-prefixed path,
/// the full Unix mode, the kind, the size and the link target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BomRecord {
    /// The `./`-prefixed path (`./` for the payload root).
    pub path: String,
    /// The full Unix mode (file-type bits + permissions).
    pub mode: u32,
    /// The record kind.
    pub kind: BomRecordKind,
    /// The file's size (directories and links carry 0).
    pub size: u32,
    /// The link target (`./link` records only).
    pub link_target: Option<String>,
}

/// One node of the tree the Bom writer encodes: the `./`-prefixed
/// path, the basename (the name the `BOMFile` block carries), the kind,
/// the mode, the size, the checksum and the link target.
struct BomNode {
    path: String,
    name: String,
    kind: BomRecordKind,
    mode: u32,
    size: u32,
    checksum: u32,
    link_target: Option<String>,
}

/// One path record the parse-back collects before the full paths are
/// rebuilt from the parent links: the record id, its parent id, the
/// basename and the info2 block bytes.
struct RawRecord {
    id: u32,
    parent: u32,
    name: String,
    info2: Box<[u8]>,
}

/// The fixed ownership and timestamps every Bom record carries (the
/// C.3 rule: no wall clock, no host metadata inside a deterministic
/// artifact).
const FIX_UID: u32 = 0;
const FIX_GID: u32 = 0;
const FIX_MTIME: u32 = 0;
/// The maximum number of path entries one leaf `BOMPaths` block
/// carries (the tooling's split size).
const LEAF_MAX: usize = 256;

/// Builds the Bom bytes over `root` (the payload tree): the walk is the
/// repo's own `hbr_fs::walk_sorted`, links recorded never followed; the
/// ids ride the breadth-first pass the tooling writes, the root is the
/// `./` record, ownership and timestamps fixed, file checksums the real
/// CRC-32 of the content.
///
/// # Errors
///
/// [`DistError::PkgSourceInvalid`] when the tree is unreadable.
pub(crate) fn build_bom(root: &Path) -> DistResult<Vec<u8>> {
    let nodes = collect_nodes(root)?;
    let (ids, ordered) = assign_ids(&nodes);
    // The blocks, appended in the order the tooling adds them: the
    // BomInfo, the Paths tree, then the auxiliary vars' blocks. Block
    // ids are 1-based; block 0 is the null entry.
    let mut blocks: Vec<Vec<u8>> = Vec::new();
    let bom_info_block = append_bom_info(ordered.len(), &mut blocks);
    let paths_tree_block = append_path_blocks(&ordered, &ids, &mut blocks);
    let (hl_tree_block, vindex_block, size64_tree_block) = append_aux_blocks(&mut blocks);
    // The vars region: the five vars in the tooling's order, each an
    // (index u32, length u8, name) record.
    let var_values: [(&str, u32); 5] = [
        ("BomInfo", bom_info_block),
        ("Paths", paths_tree_block),
        ("HLIndex", hl_tree_block),
        ("VIndex", vindex_block),
        ("Size64", size64_tree_block),
    ];
    Ok(assemble_bom(&var_values, &blocks))
}

/// Collects the tree's nodes keyed by their `./`-prefixed path: the
/// `.` root first, then every walked entry with its kind, mode, size,
/// CRC-32 checksum and link target.
///
/// # Errors
///
/// [`DistError::PkgSourceInvalid`] when the tree is unreadable.
fn collect_nodes(root: &Path) -> DistResult<BTreeMap<String, BomNode>> {
    let tokens = hbr_fs::walk_sorted(root).map_err(|error| DistError::PkgSourceInvalid {
        detail: format!("the payload tree {} is unreadable: {error}", root.display()),
    })?;
    let mut nodes: BTreeMap<String, BomNode> = BTreeMap::new();
    nodes.insert(
        "./".to_owned(),
        BomNode {
            path: "./".to_owned(),
            name: ".".to_owned(),
            kind: BomRecordKind::Directory,
            mode: 0o40755,
            size: 0,
            checksum: 0,
            link_target: None,
        },
    );
    for token in &tokens {
        let rel = token.as_path().to_string_lossy().replace('\\', "/");
        let from = root.join(token.as_path());
        let metadata =
            std::fs::symlink_metadata(&from).map_err(|error| DistError::PkgSourceInvalid {
                detail: format!(
                    "the payload entry {} is unreadable: {error}",
                    from.display()
                ),
            })?;
        let name = rel.rsplit('/').next().unwrap_or(&rel).to_owned();
        let path = format!("./{rel}");
        let (kind, mode, size, checksum, link_target) = if metadata.is_dir() {
            (BomRecordKind::Directory, real_mode(&metadata), 0, 0, None)
        } else if metadata.is_symlink() {
            let target =
                std::fs::read_link(&from).map_err(|error| DistError::PkgSourceInvalid {
                    detail: format!("the payload link {} is unreadable: {error}", from.display()),
                })?;
            (
                BomRecordKind::Link,
                0o120_777,
                0,
                0,
                Some(target.to_string_lossy().into_owned()),
            )
        } else {
            let data = std::fs::read(&from).map_err(|error| DistError::PkgSourceInvalid {
                detail: format!("the payload file {} is unreadable: {error}", from.display()),
            })?;
            (
                BomRecordKind::File,
                real_mode(&metadata),
                u32::try_from(data.len()).unwrap_or(u32::MAX),
                crc32(&data),
                None,
            )
        };
        nodes.insert(
            path.clone(),
            BomNode {
                path,
                name,
                kind,
                mode,
                size,
                checksum,
                link_target,
            },
        );
    }
    Ok(nodes)
}

/// Assigns the record ids breadth-first — the root is id 1, then every
/// parent's children in sorted name order, level by level — and
/// returns the id map plus the nodes ordered by id (the order the
/// blocks and the leaf entries ride).
fn assign_ids(nodes: &BTreeMap<String, BomNode>) -> (BTreeMap<String, u32>, Vec<&BomNode>) {
    let mut children_of: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in nodes.keys() {
        if path == "./" {
            continue;
        }
        let parent = node_parent_path(path);
        children_of.entry(parent).or_default().push(path.clone());
    }
    let mut ids: BTreeMap<String, u32> = BTreeMap::new();
    let mut queue = vec!["./".to_owned()];
    let mut next_id = 0u32;
    while let Some(path) = queue.first().cloned() {
        queue.remove(0);
        next_id += 1;
        ids.insert(path.clone(), next_id);
        if let Some(children) = children_of.get(&path) {
            for child in children {
                queue.push(child.clone());
            }
        }
    }
    let ordered: Vec<&BomNode> = {
        let mut by_id: Vec<(u32, &BomNode)> =
            nodes.iter().map(|(path, node)| (ids[path], node)).collect();
        by_id.sort_by_key(|(id, _)| *id);
        by_id.into_iter().map(|(_, node)| node).collect()
    };
    (ids, ordered)
}

/// Appends a block and returns its id (1-based; block 0 is the null
/// entry the block table opens with).
fn add_block(bytes: Vec<u8>, blocks: &mut Vec<Vec<u8>>) -> u32 {
    blocks.push(bytes);
    u32::try_from(blocks.len()).unwrap_or(u32::MAX)
}

/// Appends the `BomInfo` block: version 1, `numberOfPaths` = the
/// record count + 1, one zero `BOMInfoEntry`.
fn append_bom_info(count: usize, blocks: &mut Vec<Vec<u8>>) -> u32 {
    let num = u32::try_from(count).unwrap_or(u32::MAX);
    let mut bom_info = Vec::new();
    bom_info.extend_from_slice(&1u32.to_be_bytes());
    bom_info.extend_from_slice(&num.saturating_add(1).to_be_bytes());
    bom_info.extend_from_slice(&1u32.to_be_bytes());
    bom_info.extend_from_slice(&[0u8; 16]); // one zero BOMInfoEntry
    add_block(bom_info, blocks)
}

/// The `BOMPathInfo2` block of one node: the type, the fixed unknowns,
/// the mode, the fixed ownership and timestamp, the size, the CRC-32
/// checksum and the link target (its length carries the NUL).
fn append_info2_block(node: &BomNode, blocks: &mut Vec<Vec<u8>>) -> u32 {
    let mut info2 = Vec::new();
    info2.push(node.kind.number());
    info2.push(1); // unknown0
    info2.extend_from_slice(&3u16.to_be_bytes()); // architecture
    info2.extend_from_slice(&u16::try_from(node.mode).unwrap_or(u16::MAX).to_be_bytes());
    info2.extend_from_slice(&FIX_UID.to_be_bytes());
    info2.extend_from_slice(&FIX_GID.to_be_bytes());
    info2.extend_from_slice(&FIX_MTIME.to_be_bytes());
    info2.extend_from_slice(&node.size.to_be_bytes());
    info2.push(1); // unknown1
    info2.extend_from_slice(&node.checksum.to_be_bytes());
    let link_len = node.link_target.as_ref().map_or(0u32, |target| {
        u32::try_from(target.len() + 1).unwrap_or(u32::MAX)
    });
    info2.extend_from_slice(&link_len.to_be_bytes());
    if let Some(target) = &node.link_target {
        info2.extend_from_slice(target.as_bytes());
        info2.push(0);
    }
    add_block(info2, blocks)
}

/// The `info1` and `BOMFile` blocks of one node: (id, `info2` index)
/// and (parent id, NUL-terminated basename) — the root itself carries
/// no parent. The two index words push onto the leaf's entry pair.
fn append_node_blocks(
    node: &BomNode,
    ids: &BTreeMap<String, u32>,
    leaf: &mut Vec<u8>,
    blocks: &mut Vec<Vec<u8>>,
) -> u32 {
    let info2_block = append_info2_block(node, blocks);
    let mut info1 = Vec::new();
    info1.extend_from_slice(&ids[&node.path].to_be_bytes());
    info1.extend_from_slice(&info2_block.to_be_bytes());
    let info1_block = add_block(info1, blocks);
    leaf.extend_from_slice(&info1_block.to_be_bytes());
    let parent = if node.path == "./" {
        0
    } else {
        ids.get(&node_parent_path(&node.path)).copied().unwrap_or(0)
    };
    let mut file = Vec::new();
    file.extend_from_slice(&parent.to_be_bytes());
    file.extend_from_slice(node.name.as_bytes());
    file.push(0);
    let file_block = add_block(file, blocks);
    leaf.extend_from_slice(&file_block.to_be_bytes());
    file_block
}

/// Appends the leaf `BOMPaths` blocks of ≤256 entries each (the leaf
/// linkage patched after every leaf exists) and returns the leaf ids
/// plus the last file-info block (the root block's index1 filler).
fn append_leaf_blocks(
    ordered: &[&BomNode],
    ids: &BTreeMap<String, u32>,
    blocks: &mut Vec<Vec<u8>>,
) -> (Vec<u32>, u32) {
    let mut leaf_ids: Vec<u32> = Vec::new();
    let mut last_file_info = 0u32;
    for chunk in ordered.chunks(LEAF_MAX) {
        let mut leaf = Vec::new();
        leaf.extend_from_slice(&1u16.to_be_bytes()); // isLeaf
        leaf.extend_from_slice(&u16::try_from(chunk.len()).unwrap_or(u16::MAX).to_be_bytes());
        leaf.extend_from_slice(&0u32.to_be_bytes()); // forward
        leaf.extend_from_slice(&0u32.to_be_bytes()); // backward
        for node in chunk {
            last_file_info = append_node_blocks(node, ids, &mut leaf, blocks);
        }
        leaf_ids.push(add_block(leaf, blocks));
    }
    for (at, id) in leaf_ids.iter().enumerate() {
        let leaf = &mut blocks[usize::try_from(*id).unwrap_or(usize::MAX) - 1];
        if at > 0 {
            leaf[8..12].copy_from_slice(&leaf_ids[at - 1].to_be_bytes()); // backward
        }
        if at + 1 < leaf_ids.len() {
            leaf[4..8].copy_from_slice(&leaf_ids[at + 1].to_be_bytes()); // forward
        }
    }
    (leaf_ids, last_file_info)
}

/// Appends the `Paths` var's blocks: the leaf `BOMPaths` blocks (a root
/// block over the leaves when there is more than one leaf), then the
/// `BOMTree` block naming the paths child — and returns the tree
/// block's id.
fn append_path_blocks(
    ordered: &[&BomNode],
    ids: &BTreeMap<String, u32>,
    blocks: &mut Vec<Vec<u8>>,
) -> u32 {
    let num = u32::try_from(ordered.len()).unwrap_or(u32::MAX);
    let (leaf_ids, last_file_info) = append_leaf_blocks(ordered, ids, blocks);
    let paths_block = if leaf_ids.len() > 1 {
        let mut root_paths = Vec::new();
        root_paths.extend_from_slice(&0u16.to_be_bytes()); // isLeaf
        root_paths.extend_from_slice(
            &u16::try_from(leaf_ids.len())
                .unwrap_or(u16::MAX)
                .to_be_bytes(),
        );
        root_paths.extend_from_slice(&0u32.to_be_bytes()); // forward
        root_paths.extend_from_slice(&0u32.to_be_bytes()); // backward
        for leaf in &leaf_ids {
            root_paths.extend_from_slice(&leaf.to_be_bytes()); // index0
            root_paths.extend_from_slice(&last_file_info.to_be_bytes()); // index1
        }
        add_block(root_paths, blocks)
    } else {
        leaf_ids[0]
    };
    let mut tree = Vec::new();
    tree.extend_from_slice(b"tree");
    tree.extend_from_slice(&1u32.to_be_bytes());
    tree.extend_from_slice(&paths_block.to_be_bytes());
    tree.extend_from_slice(&4096u32.to_be_bytes()); // blockSize
    tree.extend_from_slice(&num.to_be_bytes()); // pathCount
    tree.push(0); // unknown3
    add_block(tree, blocks)
}

/// The empty `BOMPaths` block the auxiliary vars' trees carry.
fn empty_paths_block() -> Vec<u8> {
    let mut empty = Vec::new();
    empty.extend_from_slice(&1u16.to_be_bytes()); // isLeaf
    empty.extend_from_slice(&0u16.to_be_bytes()); // count
    empty.extend_from_slice(&0u32.to_be_bytes()); // forward
    empty.extend_from_slice(&0u32.to_be_bytes()); // backward
    empty
}

/// The `BOMTree` block at `block_size` naming `child`.
fn tree_block(child: u32, block_size: u32) -> Vec<u8> {
    let mut tree = Vec::new();
    tree.extend_from_slice(b"tree");
    tree.extend_from_slice(&1u32.to_be_bytes());
    tree.extend_from_slice(&child.to_be_bytes());
    tree.extend_from_slice(&block_size.to_be_bytes());
    tree.extend_from_slice(&0u32.to_be_bytes()); // pathCount
    tree.push(0); // unknown3
    tree
}

/// Appends the auxiliary vars' blocks (`HLIndex`, `VIndex`, `Size64`),
/// each with their empty `BOMPaths` child — exactly the shapes the
/// tooling writes — and returns the three tree/index block ids.
fn append_aux_blocks(blocks: &mut Vec<Vec<u8>>) -> (u32, u32, u32) {
    let hl_child = add_block(empty_paths_block(), blocks);
    let hl_tree_block = add_block(tree_block(hl_child, 4096), blocks);
    let v_child = add_block(empty_paths_block(), blocks);
    let v_tree_block = add_block(tree_block(v_child, 128), blocks);
    let mut vindex = Vec::new();
    vindex.extend_from_slice(&1u32.to_be_bytes()); // unknown0
    vindex.extend_from_slice(&v_tree_block.to_be_bytes()); // indexToVTree
    vindex.extend_from_slice(&0u32.to_be_bytes()); // unknown2
    vindex.push(0); // unknown3
    let vindex_block = add_block(vindex, blocks);
    let s_child = add_block(empty_paths_block(), blocks);
    let size64_tree_block = add_block(tree_block(s_child, 4096), blocks);
    (hl_tree_block, vindex_block, size64_tree_block)
}

/// Assembles the Bom file: the 512-byte header (mostly zero padding) |
/// the vars region | the blocks | the block table | the free list. The
/// block addresses are absolute file offsets.
fn assemble_bom(var_values: &[(&str, u32); 5], blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut vars = Vec::new();
    vars.extend_from_slice(
        &u32::try_from(var_values.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    for (name, index) in var_values {
        vars.extend_from_slice(&index.to_be_bytes());
        vars.push(u8::try_from(name.len()).unwrap_or(u8::MAX));
        vars.extend_from_slice(name.as_bytes());
    }
    let vars_len = vars.len();
    let blocks_len: usize = blocks.iter().map(Vec::len).sum();
    let block_table_len = 4 + 8 * (blocks.len() + 1); // + the null block 0
    let free_list_len = 4 + 8 * 2;
    let mut out = vec![0u8; 512];
    out[0..8].copy_from_slice(b"BOMStore");
    out[8..12].copy_from_slice(&1u32.to_be_bytes()); // version
    out[12..16].copy_from_slice(
        &u32::try_from(blocks.len() + 1)
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    let index_offset = 512 + vars_len + blocks_len;
    out[16..20].copy_from_slice(
        &u32::try_from(index_offset)
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    out[20..24].copy_from_slice(
        &u32::try_from(block_table_len + free_list_len)
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    out[24..28].copy_from_slice(&512u32.to_be_bytes()); // varsOffset
    out[28..32].copy_from_slice(&u32::try_from(vars_len).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(&vars);
    for block in blocks {
        out.extend_from_slice(block);
    }
    // The block table: the null entry first, then every block's
    // absolute address and length.
    out.extend_from_slice(
        &u32::try_from(blocks.len() + 1)
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    out.extend_from_slice(&0u32.to_be_bytes()); // the null entry
    out.extend_from_slice(&0u32.to_be_bytes());
    // The addresses are absolute file offsets: the entries region
    // starts right after the header and the vars.
    let mut at = 512 + vars_len;
    for block in blocks {
        out.extend_from_slice(&u32::try_from(at).unwrap_or(u32::MAX).to_be_bytes());
        out.extend_from_slice(&u32::try_from(block.len()).unwrap_or(u32::MAX).to_be_bytes());
        at += block.len();
    }
    // The free list: no free blocks, two null pointers.
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&[0u8; 16]);
    out
}

/// The parent path of a `./`-prefixed node path (`./` for the root's
/// children, `./bin` for `./bin/run` — the keys the id map carries).
fn node_parent_path(path: &str) -> String {
    let stripped = path.strip_suffix('/').unwrap_or(path);
    match stripped.rfind('/') {
        Some(at) if at > 1 => stripped[..at].to_owned(),
        _ => "./".to_owned(),
    }
}

/// The Unix mode the tree entry carries (Unix reports the real mode;
/// off Unix the platform reports none, so the fixed fallbacks ride).
/// `pub(crate)`: the pkg builder's cpio entries ride the same rule.
#[cfg(unix)]
pub(crate) fn real_mode(metadata: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::MetadataExt;
    metadata.mode()
}

#[cfg(not(unix))]
pub(crate) fn real_mode(_metadata: &std::fs::Metadata) -> u32 {
    0o40755
}

/// Parses a Bom the writer produced back: every path record's path,
/// mode, kind, size and link target. The reader walks the block table,
/// follows the `Paths` var's tree and rebuilds the full paths from the
/// parent links.
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the Bom does not parse.
///
/// # Panics
///
/// None: every field read is bounds-checked with `get`.
pub(crate) fn parse_bom(bytes: &[u8]) -> DistResult<Vec<BomRecord>> {
    let bad = |detail: String| DistError::PkgContainerUnreadable { detail };
    if bytes.len() < 512 || bytes[0..8] != *b"BOMStore" {
        return Err(bad("the BOM header does not match".to_owned()));
    }
    let u32_at = |at: usize| -> DistResult<u32> {
        let four = bytes
            .get(at..at + 4)
            .ok_or_else(|| bad("the BOM header ends mid-field".to_owned()))?;
        Ok(u32::from_be_bytes(four.try_into().expect("u32 slice")))
    };
    let vars_offset = u32_at(24)? as usize;
    let vars_length = u32_at(28)? as usize;
    let index_offset = u32_at(16)? as usize;
    let paths_id = find_paths_var(bytes, vars_offset, vars_length)?;
    let tree = bom_block(bytes, index_offset, paths_id)?;
    if tree.len() < 21 || &tree[0..4] != b"tree" {
        return Err(bad("the BOM Paths var is not a tree".to_owned()));
    }
    let child = u32::from_be_bytes(tree[8..12].try_into().expect("child"));
    let raws = walk_paths(bytes, index_offset, child)?;
    reconstruct_paths(&raws)
}

/// Locates the `Paths` var in the vars region and returns its value
/// block's id.
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the vars region does not
/// parse or carries no `Paths` var.
fn find_paths_var(bytes: &[u8], vars_offset: usize, vars_length: usize) -> DistResult<u32> {
    let bad = |detail: String| DistError::PkgContainerUnreadable { detail };
    let vars = bytes
        .get(vars_offset..vars_offset + vars_length)
        .ok_or_else(|| bad("the BOM vars region ends early".to_owned()))?;
    let count = u32::from_be_bytes(
        vars[0..4]
            .try_into()
            .map_err(|_| bad("the BOM vars region is empty".to_owned()))?,
    ) as usize;
    let mut paths_block_id = None;
    let mut at = 4usize;
    for _ in 0..count {
        let Some(header) = vars.get(at..at + 5) else {
            return Err(bad("the BOM vars end early".to_owned()));
        };
        let index = u32::from_be_bytes(header[0..4].try_into().expect("index"));
        let len = header[4] as usize;
        let Some(name) = vars.get(at + 5..at + 5 + len) else {
            return Err(bad("the BOM var name ends early".to_owned()));
        };
        if name == b"Paths" {
            paths_block_id = Some(index);
        }
        at += 5 + len;
    }
    paths_block_id.ok_or_else(|| bad("the BOM carries no Paths var".to_owned()))
}

/// The block-table accessor: the (address, length) pair of block `id`
/// (1-based; block 0 is the null entry) and the bytes it names.
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the table or the block
/// ends early.
fn bom_block(bytes: &[u8], index_offset: usize, id: u32) -> DistResult<&[u8]> {
    let bad = |detail: String| DistError::PkgContainerUnreadable { detail };
    if id == 0 {
        return Err(bad("the BOM references the null block".to_owned()));
    }
    let at = index_offset
        + 4
        + 8 * usize::try_from(id).map_err(|_| bad("block id overflow".to_owned()))?;
    let at = bytes
        .get(at..at + 8)
        .ok_or_else(|| bad("the BOM block table ends early".to_owned()))?;
    let address = u32::from_be_bytes(at[0..4].try_into().expect("address")) as usize;
    let length = u32::from_be_bytes(at[4..8].try_into().expect("length")) as usize;
    bytes
        .get(address..address + length)
        .ok_or_else(|| bad("the BOM block ends early".to_owned()))
}

/// Walks the `BOMPaths` blocks from the tree's child: leaves carry the
/// per-entry index pairs (`info1` block, `BOMFile` block); a root
/// block's entries point at leaves. Every record becomes a
/// [`RawRecord`].
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when any block does not parse
/// or the tree is cyclic.
fn walk_paths(bytes: &[u8], index_offset: usize, child: u32) -> DistResult<Vec<RawRecord>> {
    let bad = |detail: String| DistError::PkgContainerUnreadable { detail };
    let mut raws: Vec<RawRecord> = Vec::new();
    let mut frontier = vec![child];
    let mut steps = 0usize;
    while let Some(id) = frontier.pop() {
        steps += 1;
        if steps > 4096 {
            return Err(bad("the BOM paths tree is cyclic".to_owned()));
        }
        let paths = bom_block(bytes, index_offset, id)?;
        if paths.len() < 12 {
            return Err(bad("the BOM paths block is short".to_owned()));
        }
        let is_leaf = u16::from_be_bytes(paths[0..2].try_into().expect("isLeaf")) == 1;
        let count = usize::from(u16::from_be_bytes(paths[2..4].try_into().expect("count")));
        for at in 0..count {
            let entry_at = 12 + at * 8;
            let Some(pair) = paths.get(entry_at..entry_at + 8) else {
                return Err(bad("the BOM paths block ends early".to_owned()));
            };
            let index0 = u32::from_be_bytes(pair[0..4].try_into().expect("index0"));
            let index1 = u32::from_be_bytes(pair[4..8].try_into().expect("index1"));
            if is_leaf {
                raws.push(read_raw_record(bytes, index_offset, index0, index1)?);
            } else {
                frontier.push(index0);
            }
        }
    }
    raws.sort_by_key(|raw| raw.id);
    Ok(raws)
}

/// Reads one leaf entry out of its `info1` block (id, `info2` index)
/// and `BOMFile` block (parent id, NUL-terminated basename).
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when either block does not
/// parse.
fn read_raw_record(
    bytes: &[u8],
    index_offset: usize,
    info1_id: u32,
    file_id: u32,
) -> DistResult<RawRecord> {
    let bad = |detail: String| DistError::PkgContainerUnreadable { detail };
    let info1 = bom_block(bytes, index_offset, info1_id)?;
    let file = bom_block(bytes, index_offset, file_id)?;
    if info1.len() < 8 {
        return Err(bad("the BOM path info block is short".to_owned()));
    }
    let id = u32::from_be_bytes(info1[0..4].try_into().expect("id"));
    let info2 = bom_block(
        bytes,
        index_offset,
        u32::from_be_bytes(info1[4..8].try_into().expect("index")),
    )?;
    if file.len() < 5 {
        return Err(bad("the BOM file block is short".to_owned()));
    }
    let parent = u32::from_be_bytes(file[0..4].try_into().expect("parent"));
    let name = std::str::from_utf8(&file[4..])
        .map_err(|_| bad("the BOM file name is not UTF-8".to_owned()))?
        .trim_end_matches('\0')
        .to_owned();
    Ok(RawRecord {
        id,
        parent,
        name,
        info2: info2.to_vec().into_boxed_slice(),
    })
}

/// Rebuilds the full records: the info2 block's kind/mode/size/link
/// decode and the `./`-prefixed path from the parent chain (the root's
/// own name is the "." the chain ends with; it drops out of the join).
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when an info2 block does not
/// parse or a parent chain breaks or cycles.
fn reconstruct_paths(raws: &[RawRecord]) -> DistResult<Vec<BomRecord>> {
    let bad = |detail: String| DistError::PkgContainerUnreadable { detail };
    let by_id: BTreeMap<u32, &RawRecord> = raws.iter().map(|raw| (raw.id, raw)).collect();
    let mut found = Vec::new();
    for raw in raws {
        let info2 = &raw.info2;
        if info2.len() < 31 {
            return Err(bad("the BOM path info2 block is short".to_owned()));
        }
        let kind = BomRecordKind::from_number(info2[0])
            .ok_or_else(|| bad(format!("the BOM path type {} is undocumented", info2[0])))?;
        let mode = u32::from(u16::from_be_bytes(info2[4..6].try_into().expect("mode")));
        let size = u32::from_be_bytes(info2[18..22].try_into().expect("size"));
        let link_len = u32::from_be_bytes(info2[27..31].try_into().expect("link length")) as usize;
        let link_target = if link_len > 1 {
            let Some(target) = info2.get(31..31 + link_len - 1) else {
                return Err(bad("the BOM link target ends early".to_owned()));
            };
            Some(
                std::str::from_utf8(target)
                    .map_err(|_| bad("the BOM link target is not UTF-8".to_owned()))?
                    .to_owned(),
            )
        } else {
            None
        };
        let mut segments = vec![raw.name.clone()];
        let mut cursor = raw.parent;
        let mut hops = 0usize;
        while cursor >= 1 {
            hops += 1;
            if hops > 4096 {
                return Err(bad("the BOM parent chain is cyclic".to_owned()));
            }
            let Some(node) = by_id.get(&cursor) else {
                return Err(bad("the BOM parent chain breaks early".to_owned()));
            };
            segments.push(node.name.clone());
            cursor = node.parent;
        }
        segments.reverse();
        let path = if segments.len() == 1 {
            "./".to_owned()
        } else {
            format!("./{}", segments[1..].join("/"))
        };
        found.push(BomRecord {
            path,
            mode,
            kind,
            size,
            link_target,
        });
    }
    Ok(found)
}
