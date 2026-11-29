//! The Windows rules for a private vault folder and its files, as data so
//! they can be tested anywhere. `src/windows/sys.rs` reads a real file's
//! owner and DACL into [`Security`]; [`accepts`] decides.
//!
//! `apps/windows/src/Keyshoal.Core/VaultDirectory.cs` and
//! `tests/check-windows-vault-acl.ps1` apply the same rules.

/// Well-known SIDs, in string form.
pub const LOCAL_SYSTEM: &str = "S-1-5-18";
pub const ADMINISTRATORS: &str = "S-1-5-32-544";

// The Windows SDK values, checked against windows-sys in src/windows/sys.rs.
pub const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
pub const OBJECT_INHERIT_ACE: u8 = 0x1;
pub const CONTAINER_INHERIT_ACE: u8 = 0x2;
pub const INHERIT_ONLY_ACE: u8 = 0x8;
pub const FILE_ALL_ACCESS: u32 = 0x001F_01FF;
pub const GENERIC_ALL: u32 = 0x1000_0000;

/// One ACE. `trustee` is empty for an ACE that is not access-allowed, since
/// only that type has its SID where this code reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ace {
    pub kind: u8,
    pub flags: u8,
    pub mask: u32,
    pub trustee: String,
}

/// A file's or folder's owner and DACL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Security {
    pub owner: String,
    /// `SE_DACL_PROTECTED`: the DACL does not inherit from the parent.
    pub protected: bool,
    pub aces: Vec<Ace>,
}

/// The security descriptor (SDDL) for a new private vault folder: owned by
/// `user`, protected, with full control for the user and SYSTEM, inherited
/// by files and subfolders.
pub fn directory_sddl(user: &str) -> String {
    format!("O:{user}D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)")
}

/// The security descriptor for the broker's pipe: owned by `user`, who alone
/// has access.
pub fn pipe_sddl(user: &str) -> String {
    format!("O:{user}D:P(A;;GA;;;{user})")
}

/// Whether `security` is private to `user`:
///
/// - the owner is the user; a file may also be owned by Administrators or
///   SYSTEM (an elevated process may have written it);
/// - a folder's DACL is protected;
/// - every ACE allows (no deny, audit or object ACEs), and its trustee is the
///   user or SYSTEM;
/// - one of the user's ACEs applies to the object itself (not inherit-only),
///   grants full control, and on a folder is inherited by files and
///   subfolders.
pub fn accepts(security: &Security, user: &str, directory: bool) -> bool {
    let owner = &security.owner;
    if owner != user && (directory || (owner != ADMINISTRATORS && owner != LOCAL_SYSTEM)) {
        return false;
    }
    if directory && !security.protected {
        return false;
    }
    let mut has_user = false;
    for ace in &security.aces {
        if ace.kind != ACCESS_ALLOWED_ACE_TYPE {
            return false;
        }
        if ace.trustee == user {
            let both = OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE;
            let children = ace.flags & both == both;
            let full = ace.mask & FILE_ALL_ACCESS == FILE_ALL_ACCESS || ace.mask & GENERIC_ALL != 0;
            if ace.flags & INHERIT_ONLY_ACE == 0 && (!directory || children) && full {
                has_user = true;
            }
        } else if ace.trustee != LOCAL_SYSTEM {
            return false;
        }
    }
    has_user
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "S-1-5-21-1-2-3-1001";
    const OTHER: &str = "S-1-5-21-1-2-3-1002";
    const USERS: &str = "S-1-5-32-545";
    const OICI: u8 = OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE;
    /// The flag a file's ACEs get when they come from the folder.
    const INHERITED: u8 = 0x10;

    fn ace(trustee: &str, flags: u8, mask: u32) -> Ace {
        Ace {
            kind: ACCESS_ALLOWED_ACE_TYPE,
            flags,
            mask,
            trustee: trustee.into(),
        }
    }

    /// What `--private-directory` creates.
    fn folder() -> Security {
        Security {
            owner: USER.into(),
            protected: true,
            aces: vec![
                ace(USER, OICI, FILE_ALL_ACCESS),
                ace(LOCAL_SYSTEM, OICI, FILE_ALL_ACCESS),
            ],
        }
    }

    /// A file written into that folder.
    fn file() -> Security {
        Security {
            owner: USER.into(),
            protected: false,
            aces: vec![
                ace(USER, INHERITED, FILE_ALL_ACCESS),
                ace(LOCAL_SYSTEM, INHERITED, FILE_ALL_ACCESS),
            ],
        }
    }

    #[test]
    fn sddl_strings() {
        assert_eq!(
            directory_sddl(USER),
            "O:S-1-5-21-1-2-3-1001D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1001)(A;OICI;FA;;;SY)"
        );
        assert_eq!(
            pipe_sddl(USER),
            "O:S-1-5-21-1-2-3-1001D:P(A;;GA;;;S-1-5-21-1-2-3-1001)"
        );
    }

    #[test]
    fn accepts_the_private_folder_and_its_files() {
        assert!(accepts(&folder(), USER, true));
        assert!(accepts(&file(), USER, false));
        // GENERIC_ALL counts as full control; SYSTEM's ACE is optional.
        let mut generic = file();
        generic.aces = vec![ace(USER, 0, GENERIC_ALL)];
        assert!(accepts(&generic, USER, false));
        // A file an elevated process wrote.
        for owner in [ADMINISTRATORS, LOCAL_SYSTEM] {
            let mut owned = file();
            owned.owner = owner.into();
            assert!(accepts(&owned, USER, false), "{owner}");
        }
    }

    #[test]
    fn refuses_another_owner() {
        let mut other = file();
        other.owner = OTHER.into();
        assert!(!accepts(&other, USER, false));
        // A folder must be the user's own.
        for owner in [ADMINISTRATORS, LOCAL_SYSTEM, OTHER] {
            let mut owned = folder();
            owned.owner = owner.into();
            assert!(!accepts(&owned, USER, true), "{owner}");
        }
    }

    #[test]
    fn refuses_an_inheriting_folder() {
        let mut open = folder();
        open.protected = false;
        assert!(!accepts(&open, USER, true));
    }

    #[test]
    fn refuses_other_trustees_and_other_ace_types() {
        for trustee in [USERS, ADMINISTRATORS, OTHER, "S-1-1-0"] {
            let mut shared = file();
            shared.aces.push(ace(trustee, INHERITED, 0x0012_0089));
            assert!(!accepts(&shared, USER, false), "{trustee}");
            let mut shared = folder();
            shared.aces.push(ace(trustee, OICI, FILE_ALL_ACCESS));
            assert!(!accepts(&shared, USER, true), "{trustee}");
        }
        // A deny ACE (type 1), even for someone else, is not ours to judge.
        let mut denied = file();
        denied.aces.insert(
            0,
            Ace {
                kind: 1,
                flags: 0,
                mask: FILE_ALL_ACCESS,
                trustee: String::new(),
            },
        );
        assert!(!accepts(&denied, USER, false));
    }

    #[test]
    fn needs_a_full_control_ace_for_the_user() {
        // No ACEs at all.
        let mut empty = file();
        empty.aces.clear();
        assert!(!accepts(&empty, USER, false));
        // Only SYSTEM.
        let mut system = file();
        system.aces.remove(0);
        assert!(!accepts(&system, USER, false));
        // Read and write but not full control.
        let mut partial = file();
        partial.aces[0].mask = 0x0012_019F;
        assert!(!accepts(&partial, USER, false));
        // Inherit-only does not apply to the object itself.
        let mut inherit_only = folder();
        inherit_only.aces[0].flags |= INHERIT_ONLY_ACE;
        assert!(!accepts(&inherit_only, USER, true));
        // A folder's ACE must reach both files and subfolders.
        for flags in [0, OBJECT_INHERIT_ACE, CONTAINER_INHERIT_ACE] {
            let mut shallow = folder();
            shallow.aces[0].flags = flags;
            assert!(!accepts(&shallow, USER, true), "{flags}");
        }
        // A second, weaker ACE for the user is fine once one is full.
        let mut extra = folder();
        extra.aces.push(ace(USER, 0, 0x0012_0089));
        assert!(accepts(&extra, USER, true));
    }
}
