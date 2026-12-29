use crate::space::Control;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{File, OpenOptions},
    mem::size_of,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, Prefix},
    ptr,
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW,
            GetVolumeInformationW,
        },
        System::{
            IO::DeviceIoControl,
            Ioctl::{
                FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
                FSCTL_READ_USN_JOURNAL, READ_USN_JOURNAL_DATA_V1, USN_JOURNAL_DATA_V0,
            },
        },
    },
    core::PCWSTR,
};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Mark {
    pub drive: u8,
    pub serial: u64,
    journal: u64,
    next: i64,
}

pub(super) struct Journal {
    pub mark: Mark,
    first: i64,
    file: File,
}

pub(super) fn drive(path: &Path) -> Option<u8> {
    match path.components().next()? {
        Component::Prefix(p) => match p.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                Some(letter.to_ascii_uppercase())
            }
            _ => None,
        },
        _ => None,
    }
}

fn control_code(
    file: &File,
    code: u32,
    input: Option<&READ_USN_JOURNAL_DATA_V1>,
    output: &mut [u8],
) -> Option<usize> {
    let mut count = 0u32;
    // The handle is synchronous and all pointers refer to live, bounded buffers.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            code,
            input.map(|p| ptr::from_ref(p).cast()),
            if input.is_some() {
                size_of::<READ_USN_JOURNAL_DATA_V1>() as u32
            } else {
                0
            },
            Some(output.as_mut_ptr().cast()),
            output.len() as u32,
            Some(&mut count),
            None,
        )
    }
    .ok()?;
    (count as usize <= output.len()).then_some(count as usize)
}

impl Journal {
    // Opening a volume only requests access available to the current process.
    // No create/enable/resize journal control code is used.
    pub(super) fn open(letter: u8) -> Option<Self> {
        let root: Vec<u16> = format!("{}:\\\0", letter as char).encode_utf16().collect();
        let mut serial = 0;
        let mut fs_name = [0u16; 32];
        unsafe {
            let p = PCWSTR(root.as_ptr());
            if !matches!(GetDriveTypeW(p), 2 | 3) {
                return None;
            }
            GetVolumeInformationW(p, None, Some(&mut serial), None, None, Some(&mut fs_name))
                .ok()?;
        }
        if !fs_name
            .iter()
            .copied()
            .take_while(|&c| c != 0)
            .eq("NTFS".encode_utf16())
        {
            return None;
        }
        let device = format!(r"\\.\{}:", letter as char);
        let mut output = [0u8; 128];
        let file = OpenOptions::new()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
            .open(device)
            .ok()?;
        let n = control_code(&file, FSCTL_QUERY_USN_JOURNAL, None, &mut output)?;
        if n < size_of::<USN_JOURNAL_DATA_V0>() {
            return None;
        }
        // The V0 prefix is also present in the V1 and V2 query results.
        let data = unsafe { ptr::read_unaligned(output.as_ptr().cast::<USN_JOURNAL_DATA_V0>()) };
        let first = data.FirstUsn.max(data.LowestValidUsn);
        if data.NextUsn < first || data.UsnJournalID == 0 {
            return None;
        }
        Some(Self {
            mark: Mark {
                drive: letter,
                serial: u64::from(serial),
                journal: data.UsnJournalID,
                next: data.NextUsn,
            },
            first,
            file,
        })
    }

    // Reuse cached names only after reading a continuous run of records on
    // the same volume and journal. Names may be redacted on unprivileged
    // handles, so invalidation is by file and parent reference number.
    pub(super) fn changes(
        &self,
        old: &Mark,
        control: &Control,
    ) -> Result<Option<HashSet<u64>>, String> {
        if old.drive != self.mark.drive
            || old.serial != self.mark.serial
            || old.journal != self.mark.journal
            || old.next < self.first
            || old.next > self.mark.next
        {
            return Ok(None);
        }
        let mut ids = HashSet::new();
        let mut cursor = old.next;
        let mut buffer = vec![0u8; 256 * 1024];
        let mut code = FSCTL_READ_UNPRIVILEGED_USN_JOURNAL;
        while cursor < self.mark.next {
            control.check()?;
            let request = READ_USN_JOURNAL_DATA_V1 {
                StartUsn: cursor,
                UsnJournalID: self.mark.journal,
                ReasonMask: u32::MAX,
                MinMajorVersion: 2,
                MaxMajorVersion: 2,
                ..Default::default()
            };
            let read = control_code(&self.file, code, Some(&request), &mut buffer).or_else(|| {
                if code == FSCTL_READ_USN_JOURNAL {
                    return None;
                }
                code = FSCTL_READ_USN_JOURNAL;
                control_code(&self.file, code, Some(&request), &mut buffer)
            });
            let Some(n) = read.filter(|&n| n >= 8) else {
                return Ok(None);
            };
            let next = i64::from_le_bytes(buffer[..8].try_into().unwrap());
            if next <= cursor {
                return Ok(None);
            }
            let mut records = &buffer[8..n];
            while !records.is_empty() {
                // USN_RECORD_V2 has 60 fixed bytes before its variable name.
                if records.len() < 60 {
                    return Ok(None);
                }
                let len = u32::from_le_bytes(records[..4].try_into().unwrap()) as usize;
                let version = u16::from_le_bytes(records[4..6].try_into().unwrap());
                if version != 2 || len < 60 || len > records.len() {
                    return Ok(None);
                }
                let id = u64::from_le_bytes(records[8..16].try_into().unwrap());
                let parent = u64::from_le_bytes(records[16..24].try_into().unwrap());
                if id == 0 || parent == 0 {
                    return Ok(None);
                }
                ids.insert(id);
                ids.insert(parent);
                // Bound memory on a very stale index. A fresh traversal is
                // preferable to keeping an entire busy volume's journal.
                if ids.len() > 500_000 {
                    return Ok(None);
                }
                records = &records[len..];
            }
            cursor = next;
        }
        Ok(Some(ids))
    }
}
