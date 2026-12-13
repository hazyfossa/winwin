use std::{marker::PhantomData, path::Path};

use windows::{
    Win32::{
        Foundation::{E_FAIL, E_POINTER, HANDLE, HMODULE, MEM_E_INVALID_SIZE},
        System::LibraryLoader::{
            BeginUpdateResourceW, EndUpdateResourceW, FindResourceW, LOAD_LIBRARY_AS_DATAFILE,
            LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW, LoadResource, LockResource,
            SizeofResource, UpdateResourceW,
        },
    },
    core::{Error, Free, HSTRING, PCWSTR, Result},
};

// TODO: common resource-ref type: kind; id; lang

pub const fn int_resource(id: u16) -> PCWSTR {
    PCWSTR::from_raw(id as usize as *const u16)
}

/// A resource name, either a literal string or a `MAKEINTRESOURCE` id.
///
/// String names are owned here: the resource APIs take a `PCWSTR`, and a pointer
/// into a temporary `HSTRING` would be freed before the call uses it.
pub struct ResourceId {
    name: ResourceName,
}

enum ResourceName {
    Text(HSTRING),
    Int(u16),
}

impl ResourceId {
    fn as_pcwstr(&self) -> PCWSTR {
        match &self.name {
            ResourceName::Text(text) => PCWSTR::from_raw(text.as_ptr()),
            ResourceName::Int(id) => int_resource(*id),
        }
    }
}

impl<'a> Into<ResourceId> for &'a str {
    fn into(self) -> ResourceId {
        ResourceId {
            name: ResourceName::Text(HSTRING::from(self)),
        }
    }
}

impl Into<ResourceId> for u16 {
    fn into(self) -> ResourceId {
        ResourceId {
            name: ResourceName::Int(self),
        }
    }
}

pub struct RemoteExe {
    module: HMODULE,
}

impl RemoteExe {
    pub fn open(path: &Path) -> Result<Self> {
        let path = HSTRING::from(path);
        let module = unsafe {
            LoadLibraryExW(
                &path,
                None,
                LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
            )?
        };

        Ok(Self { module })
    }

    pub fn resources(&self) -> Resources<'_> {
        // Safety: `self` owns the module for it's lifetime
        unsafe { Resources::bind_lifetime(Some(self.module)) }
    }
}

impl Drop for RemoteExe {
    fn drop(&mut self) {
        unsafe { self.module.free() };
    }
}

pub fn current_resources() -> Resources<'static> {
    // Safety: windows won't clean up resources while
    // the current app is alive
    unsafe { Resources::bind_lifetime(None) }
}

#[derive(Clone, Copy)]
pub struct Resources<'a> {
    module_ref: Option<HMODULE>,
    _p: PhantomData<&'a ()>,
}

pub mod version_info;

pub mod resource_kind {
    use crate::{private, resources::version_info::VersionInfoRef};

    pub trait T: private::Sealed {
        const ID: u16;
        type Repr<'a>;

        // TODO: propagate parse errors
        fn parse(bytes: &[u8]) -> Option<Self::Repr<'_>>;

        fn to_bytes<'a>(repr: Self::Repr<'a>) -> &'a [u8];
    }

    pub trait HasDefaultId: T {
        const DEFAULT_ID: u16;
    }

    pub struct Data;
    impl private::Sealed for Data {}
    impl T for Data {
        const ID: u16 = 10;
        type Repr<'a> = &'a [u8];

        fn parse(bytes: &[u8]) -> Option<Self::Repr<'_>> {
            Some(bytes)
        }

        fn to_bytes<'a>(repr: Self::Repr<'a>) -> &'a [u8] {
            repr
        }
    }

    pub struct VersionInfo;
    impl private::Sealed for VersionInfo {}
    impl T for VersionInfo {
        const ID: u16 = 16;
        type Repr<'a> = VersionInfoRef<'a>;

        fn parse(bytes: &[u8]) -> Option<Self::Repr<'_>> {
            VersionInfoRef::parse(bytes)
        }

        fn to_bytes<'a>(repr: Self::Repr<'a>) -> &'a [u8] {
            repr.bytes
        }
    }

    impl HasDefaultId for VersionInfo {
        const DEFAULT_ID: u16 = 1;
    }
}

impl<'a> Resources<'a> {
    // Safety: this is equivalent to an unsafe (raw pointer -> reference) cast
    // caller needs to ensure `module` is alive for `'a`
    unsafe fn bind_lifetime(module: Option<HMODULE>) -> Self {
        Self {
            module_ref: module,
            _p: PhantomData,
        }
    }

    pub fn open<Kind: resource_kind::T + resource_kind::HasDefaultId>(
        &self,
    ) -> Result<Option<Kind::Repr<'a>>> {
        self.open_id::<Kind>(Kind::DEFAULT_ID)
    }

    pub fn open_id<Kind: resource_kind::T>(
        &self,
        id: impl Into<ResourceId>,
    ) -> Result<Option<Kind::Repr<'a>>> {
        // Held for the whole call: the pointers below borrow it.
        let id = id.into();
        let lpname = id.as_pcwstr();
        let lptype = int_resource(Kind::ID);
        let hres = unsafe { FindResourceW(self.module_ref, lpname, lptype) };

        if hres.is_invalid() {
            return Ok(None);
        }

        let len = unsafe { SizeofResource(self.module_ref, hres) };
        let hmem = unsafe { LoadResource(self.module_ref, hres)? };
        let ptr = unsafe { LockResource(hmem) };

        if ptr.is_null() {
            return Err(Error::from_hresult(E_POINTER));
        }

        let bytes = if len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(ptr.cast(), len as usize) }
        };

        Kind::parse(bytes)
            .ok_or(Error::new(
                E_FAIL,
                "Parsing failure: Resource data is invalid",
            ))
            .map(Some)
    }
}

// MAKELANGID(LANG_NEUTRAL, SUBLANG_DEFAULT)
const LANG: u16 = 0x0000_0400;

pub struct ResourceUpdateTx {
    handle: HANDLE,
}

impl ResourceUpdateTx {
    pub fn open(path: &Path, allow_overwrite: bool) -> Result<Self> {
        let path = path
            .to_str()
            .ok_or(Error::new(E_FAIL, "Only utf-8 paths are supported"))?;

        let path = HSTRING::from(path);
        let handle = unsafe { BeginUpdateResourceW(&path, allow_overwrite.into()) }?;

        Ok(Self { handle })
    }

    pub fn write<Kind: resource_kind::T>(
        &mut self,
        id: impl Into<ResourceId>,
        data: Kind::Repr<'_>,
    ) -> Result<()> {
        let bytes = Kind::to_bytes(data);

        let lptype = int_resource(Kind::ID);
        // Held for the whole call: `lpname` borrows it.
        let id = id.into();
        let lpname = id.as_pcwstr();
        let lpdata = Some(bytes.as_ptr() as _);
        let wlanguage = LANG;
        let cb = bytes.len().try_into().map_err(|_| {
            Error::new(
                MEM_E_INVALID_SIZE,
                "Buffer size too big for a resource update",
            )
        })?;

        unsafe { UpdateResourceW(self.handle, lptype, lpname, wlanguage, lpdata, cb) }
    }

    pub fn commit(self) -> Result<()> {
        let this = std::mem::ManuallyDrop::new(self);
        unsafe { EndUpdateResourceW(this.handle, false) }
    }
}

impl Drop for ResourceUpdateTx {
    fn drop(&mut self) {
        let _ = unsafe { EndUpdateResourceW(self.handle, true) };
    }
}
