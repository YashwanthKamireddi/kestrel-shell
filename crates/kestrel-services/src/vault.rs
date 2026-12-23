//! History encrypted at rest: the clipboard history (`clips`) and the notification history
//! (the shell's `history`) sit on a disk another system on this machine can read, and one-time
//! codes and messages pass through both. Each of their files is sealed with AES-256-GCM
//! (`ring`) under one key that lives in the user's keyring (the Secret Service; oo7-daemon
//! here), never on the disk: Noctalia keeps its clipboard history the same way.
//!
//! A sealed file is `KEH1`, a fresh random 12-byte nonce, then the ciphertext and its 16-byte
//! tag; the magic is also the additional data, so a file of another format never opens.
//! Without the key nothing is written at all, in clear or otherwise: the histories live in
//! memory until the keyring gives it ([`keys`]), then are written out.
//!
//! The key is one Secret Service item, attributes `application=kestrel`, `purpose=history`,
//! 32 random bytes, made the first time. It is fetched over a
//! `dh-ietf1024-sha256-aes128-cbc-pkcs7` session (the spec's encrypted transfer, so the key
//! does not cross the bus in the clear): Diffie-Hellman over the 1024-bit IKE group 2, the
//! shared secret padded to the prime's 128 bytes through HKDF-SHA256 (no salt, no info) into
//! an AES-128-CBC key, PKCS#7, the IV in the secret's parameters (as the `secret-service`
//! crate and oo7 both do it).

use crypto_bigint::{
    Odd, U1024,
    modular::{FixedMontyForm, FixedMontyParams},
};
use futures::{SinkExt, Stream, StreamExt};
use std::collections::HashMap;
use std::sync::RwLock;
use zbus::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

// --- The sealed files ------------------------------------------------------------------------

const MAGIC: &[u8; 4] = b"KEH1";
const NONCE: usize = ring::aead::NONCE_LEN;
const TAG: usize = 16;

/// The history key: 32 bytes, wiped when dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct Key([u8; 32]);

impl Key {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    fn aead(&self) -> ring::aead::LessSafeKey {
        let unbound = ring::aead::UnboundKey::new(&ring::aead::AES_256_GCM, &self.0)
            .expect("a 32-byte key is an AES-256 key");
        ring::aead::LessSafeKey::new(unbound)
    }
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(..)")
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        for b in &mut self.0 {
            // SAFETY: a plain write to a byte this owns; volatile so it is not optimised away.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

/// `plain` sealed under `key`: the whole file to write. Err only when the system gives no
/// random bytes for the nonce (nothing is written then).
pub fn seal(key: &Key, plain: &[u8]) -> Result<Vec<u8>, String> {
    let mut nonce = [0u8; NONCE];
    getrandom::fill(&mut nonce).map_err(|e| format!("no random nonce: {e}"))?;
    let mut out = Vec::with_capacity(MAGIC.len() + NONCE + plain.len() + TAG);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(plain);
    let tag = key
        .aead()
        .seal_in_place_separate_tag(
            ring::aead::Nonce::assume_unique_for_key(nonce),
            ring::aead::Aad::from(MAGIC),
            &mut out[MAGIC.len() + NONCE..],
        )
        .map_err(|_| "not sealed".to_string())?;
    out.extend_from_slice(tag.as_ref());
    Ok(out)
}

/// A file's content, opened.
#[derive(Debug, PartialEq, Eq)]
pub enum Opened {
    /// It was sealed: its content.
    Sealed(Vec<u8>),
    /// It has no magic: a file from before the histories were sealed, to be sealed now and
    /// its plaintext replaced. (Plain text that happens to start with `KEH1` reads as a file
    /// that does not open, and is left as it is.)
    Plain(Vec<u8>),
}

impl Opened {
    pub fn into_inner(self) -> Vec<u8> {
        match self {
            Self::Sealed(d) | Self::Plain(d) => d,
        }
    }
}

/// A file's bytes opened with `key`; Err (why) when it is sealed but does not open: cut short,
/// changed, or sealed under another key (the keyring's item was deleted and made again).
pub fn open(key: &Key, file: Vec<u8>) -> Result<Opened, String> {
    if !file.starts_with(MAGIC) {
        return Ok(Opened::Plain(file));
    }
    if file.len() < MAGIC.len() + NONCE + TAG {
        return Err("it is cut short".into());
    }
    let mut nonce = [0u8; NONCE];
    nonce.copy_from_slice(&file[MAGIC.len()..MAGIC.len() + NONCE]);
    let mut body = file;
    body.drain(..MAGIC.len() + NONCE);
    let n = key
        .aead()
        .open_in_place(
            ring::aead::Nonce::assume_unique_for_key(nonce),
            ring::aead::Aad::from(MAGIC),
            &mut body,
        )
        .map_err(|_| {
            "it does not decrypt (changed, or sealed under a key the keyring no longer has)"
                .to_string()
        })?
        .len();
    body.truncate(n);
    Ok(Opened::Sealed(body))
}

// --- The key in this process -----------------------------------------------------------------

static KEY: RwLock<Option<Key>> = RwLock::new(None);

/// The key, once the keyring gave it to this process (`set`).
pub fn key() -> Option<Key> {
    KEY.read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// The key the keyring gave (from [`keys`] or [`fetch`]).
pub fn set(key: Key) {
    *KEY.write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(key);
}

// --- The Secret Service ----------------------------------------------------------------------

const SERVICE: &str = "org.freedesktop.secrets";
const PATH: &str = "/org/freedesktop/secrets";
const ALGORITHM: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";
/// RFC 2409's second Oakley group ("ietf-ike-grp-modp-1024"), generator 2.
const PRIME: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE649286651ECE65381FFFFFFFFFFFFFFFF";

/// What a fetch may do.
#[derive(Clone, Copy, Debug)]
pub struct Ask {
    /// Unlock a locked keyring (its password asked in kestrel's own prompt).
    pub unlock: bool,
    /// Make the key when the keyring has none yet.
    pub create: bool,
}

impl Ask {
    /// The shell's first try: unlock if need be, make the key the first time.
    pub const FIRST: Ask = Ask {
        unlock: true,
        create: true,
    };
    /// Tried again after the keyring changed: no second prompt.
    pub const AGAIN: Ask = Ask {
        unlock: false,
        create: true,
    };
    /// Only a key already there, in a keyring already open (the lock screen: no prompt can
    /// show above it, and the shell makes the key).
    pub const READ: Ask = Ask {
        unlock: false,
        create: false,
    };
}

fn attributes() -> HashMap<&'static str, &'static str> {
    HashMap::from([("application", "kestrel"), ("purpose", "history")])
}

/// One side of the session's key exchange.
struct Dh {
    private: U1024,
    public: U1024,
}

fn params() -> FixedMontyParams<{ U1024::LIMBS }> {
    FixedMontyParams::new(Odd::<U1024>::from_be_hex(PRIME))
}

impl Dh {
    fn new() -> Result<Self, String> {
        let mut bytes = [0u8; 128];
        getrandom::fill(&mut bytes).map_err(|e| format!("no random bytes: {e}"))?;
        bytes[0] &= 0x7f;
        let private = U1024::from_be_slice(&bytes);
        if private == U1024::ZERO {
            return Err("no random bytes".into());
        }
        let g = FixedMontyForm::new(&U1024::from_u8(2), &params());
        let public = g.pow(&private).retrieve();
        Ok(Self { private, public })
    }

    fn public_bytes(&self) -> Vec<u8> {
        self.public.to_be_bytes().as_ref().to_vec()
    }

    /// The AES key from the service's public key.
    fn derive(&self, peer: &[u8]) -> Result<[u8; 16], String> {
        let peer = &peer[peer.iter().position(|&b| b != 0).unwrap_or(peer.len())..];
        if peer.is_empty() || peer.len() > 128 {
            return Err("the keyring sent a bad public key".into());
        }
        let mut b = [0u8; 128];
        b[128 - peer.len()..].copy_from_slice(peer);
        let peer = U1024::from_be_slice(&b);
        let p = U1024::from_be_hex(PRIME);
        if peer <= U1024::ONE || peer >= p.wrapping_sub(&U1024::ONE) {
            return Err("the keyring sent a bad public key".into());
        }
        let shared = FixedMontyForm::new(&peer, &params())
            .pow(&self.private)
            .retrieve();
        let hk = hkdf::Hkdf::<sha2::Sha256>::new(None, shared.to_be_bytes().as_ref());
        let mut key = [0u8; 16];
        hk.expand(&[], &mut key)
            .map_err(|_| "no session key".to_string())?;
        Ok(key)
    }
}

/// A secret as the Secret Service carries it: session, parameters (the IV), value, type.
type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

/// An open Secret Service session and its AES key.
struct Session {
    path: OwnedObjectPath,
    aes: [u8; 16],
}

fn bus_err(what: &str) -> impl Fn(zbus::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}

async fn proxy<'a>(
    c: &Connection,
    path: &'a str,
    iface: &'a str,
) -> Result<zbus::Proxy<'a>, String> {
    crate::dbus::proxy(c, SERVICE, path, iface)
        .await
        .map_err(bus_err("the keyring is not on the bus"))
}

impl Session {
    async fn open(c: &Connection) -> Result<Self, String> {
        let dh = Dh::new()?;
        let svc = proxy(c, PATH, "org.freedesktop.Secret.Service").await?;
        let (output, path): (OwnedValue, OwnedObjectPath) = svc
            .call("OpenSession", &(ALGORITHM, Value::from(dh.public_bytes())))
            .await
            .map_err(bus_err("the keyring opened no session"))?;
        let peer = Vec::<u8>::try_from(output)
            .map_err(|e| format!("the keyring's session answer: {e}"))?;
        let aes = dh.derive(&peer)?;
        Ok(Self { path, aes })
    }

    fn decrypt(&self, s: &Secret) -> Result<Vec<u8>, String> {
        use cbc::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
        let iv: [u8; 16] =
            s.1.as_slice()
                .try_into()
                .map_err(|_| "the keyring sent a bad IV".to_string())?;
        cbc::Decryptor::<aes::Aes128>::new(&self.aes.into(), &iv.into())
            .decrypt_padded_vec::<Pkcs7>(&s.2)
            .map_err(|_| "the keyring's secret does not decrypt".to_string())
    }

    fn encrypt(&self, plain: &[u8]) -> Result<Secret, String> {
        use cbc::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
        let mut iv = [0u8; 16];
        getrandom::fill(&mut iv).map_err(|e| format!("no random bytes: {e}"))?;
        let value = cbc::Encryptor::<aes::Aes128>::new(&self.aes.into(), &iv.into())
            .encrypt_padded_vec::<Pkcs7>(plain);
        Ok((
            self.path.clone(),
            iv.to_vec(),
            value,
            "application/octet-stream".into(),
        ))
    }

    async fn close(&self, c: &Connection) {
        if let Ok(p) = proxy(c, self.path.as_str(), "org.freedesktop.Secret.Session").await
            && let Err(e) = p.call::<_, _, ()>("Close", &()).await
        {
            log::warn!("history key: the keyring session did not close: {e}");
        }
    }
}

/// The person said no to the keyring's prompt: not asked again.
const DISMISSED: &str = "the keyring's prompt was dismissed";

/// The keyring's prompts are drawn by its system prompter (kestrel's own: `keyring`).
const PROMPTER: &str = "org.gnome.keyring.SystemPrompter";

/// Runs a prompt the service asked for (`/`: none) until it completes; Err when dismissed or
/// the service went meanwhile.
async fn prompt(c: &Connection, path: &OwnedObjectPath) -> Result<(), String> {
    if path.as_str() == "/" {
        return Ok(());
    }
    let p = proxy(c, path.as_str(), "org.freedesktop.Secret.Prompt").await?;
    let mut done = p
        .receive_signal("Completed")
        .await
        .map_err(bus_err("the keyring's prompt"))?;
    let gone = crate::dbus::restarted(c, SERVICE)
        .await
        .map_err(bus_err("the keyring's prompt"))?;
    p.call::<_, _, ()>("Prompt", &("",))
        .await
        .map_err(bus_err("the keyring's prompt"))?;
    let completed = async {
        let m = done.next().await.ok_or("the keyring's prompt went")?;
        let (dismissed, _): (bool, OwnedValue) = m
            .body()
            .deserialize()
            .map_err(|_| "the keyring's prompt answered oddly")?;
        if dismissed { Err(DISMISSED) } else { Ok(()) }
    };
    tokio::select! {
        r = completed => r.map_err(str::to_string),
        () = gone => Err("the keyring went while asking".into()),
    }
}

async fn unlock(c: &Connection, path: &OwnedObjectPath) -> Result<(), String> {
    let svc = proxy(c, PATH, "org.freedesktop.Secret.Service").await?;
    let (_, p): (Vec<OwnedObjectPath>, OwnedObjectPath) = svc
        .call("Unlock", &(vec![path.clone()],))
        .await
        .map_err(bus_err("the keyring did not unlock"))?;
    prompt(c, &p).await
}

/// The history key from the keyring, as `ask` allows.
pub async fn fetch(ask: Ask) -> Result<Key, String> {
    let c = crate::dbus::session()
        .await
        .map_err(bus_err("no session bus"))?;
    fetch_on(&c, ask).await
}

async fn fetch_on(c: &Connection, ask: Ask) -> Result<Key, String> {
    let s = Session::open(c).await?;
    let r = fetch_in(c, &s, ask).await;
    s.close(c).await;
    r
}

async fn fetch_in(c: &Connection, s: &Session, ask: Ask) -> Result<Key, String> {
    let svc = proxy(c, PATH, "org.freedesktop.Secret.Service").await?;
    let (unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = svc
        .call("SearchItems", &(attributes(),))
        .await
        .map_err(bus_err("the keyring was not searched"))?;
    let item = match (unlocked.first(), locked.first()) {
        (Some(i), _) => Some(i),
        (None, Some(i)) if ask.unlock => {
            unlock(c, i).await?;
            Some(i)
        }
        (None, Some(_)) => return Err("the keyring is locked".into()),
        (None, None) => None,
    };
    if let Some(item) = item {
        let it = proxy(c, item.as_str(), "org.freedesktop.Secret.Item").await?;
        let secret: Secret = it
            .call("GetSecret", &(&s.path,))
            .await
            .map_err(bus_err("the keyring did not give the key"))?;
        let bytes: [u8; 32] = s
            .decrypt(&secret)?
            .try_into()
            .map_err(|_| "the keyring's history key is not 32 bytes (left as it is)".to_string())?;
        return Ok(Key(bytes));
    }
    if !ask.create {
        return Err("the keyring has no history key yet".into());
    }
    let collection: OwnedObjectPath = svc
        .call("ReadAlias", &("default",))
        .await
        .map_err(bus_err("the keyring has no default collection"))?;
    if collection.as_str() == "/" {
        return Err("the keyring has no default collection".into());
    }
    if ask.unlock {
        unlock(c, &collection).await?;
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random bytes: {e}"))?;
    let key = Key(bytes);
    let props: HashMap<&str, Value> = HashMap::from([
        (
            "org.freedesktop.Secret.Item.Label",
            Value::from("kestrel history key"),
        ),
        (
            "org.freedesktop.Secret.Item.Attributes",
            Value::from(attributes()),
        ),
    ]);
    let col = proxy(c, collection.as_str(), "org.freedesktop.Secret.Collection").await?;
    // Never replaces an item: a key that is there is never thrown away.
    let (_, p): (OwnedObjectPath, OwnedObjectPath) = col
        .call("CreateItem", &(props, s.encrypt(&key.0)?, false))
        .await
        .map_err(bus_err("the keyring did not keep a new key"))?;
    prompt(c, &p).await?;
    log::info!("history key: made and kept in the keyring");
    Ok(key)
}

/// Another program's secret from the keyring (gh's sign-in: `ci`): the first unlocked item
/// with every one of `attributes`, over the same encrypted session as the history key. Never
/// unlocks a keyring (a background read asks nothing): Ok(None) when there is no such item,
/// Err (why, in words) when the keyring is locked or not there. The secret is never logged.
pub async fn secret(attributes: &[(&str, &str)]) -> Result<Option<Vec<u8>>, String> {
    let c = crate::dbus::session()
        .await
        .map_err(bus_err("no session bus"))?;
    let s = Session::open(&c).await?;
    let r = secret_in(&c, &s, attributes).await;
    s.close(&c).await;
    r
}

async fn secret_in(
    c: &Connection,
    s: &Session,
    attributes: &[(&str, &str)],
) -> Result<Option<Vec<u8>>, String> {
    let svc = proxy(c, PATH, "org.freedesktop.Secret.Service").await?;
    let wanted: HashMap<&str, &str> = attributes.iter().copied().collect();
    let (unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = svc
        .call("SearchItems", &(wanted,))
        .await
        .map_err(bus_err("the keyring was not searched"))?;
    let Some(item) = unlocked.first() else {
        return if locked.is_empty() {
            Ok(None)
        } else {
            Err("the keyring is locked".into())
        };
    };
    let it = proxy(c, item.as_str(), "org.freedesktop.Secret.Item").await?;
    let secret: Secret = it
        .call("GetSecret", &(&s.path,))
        .await
        .map_err(bus_err("the keyring did not give the secret"))?;
    s.decrypt(&secret).map(Some)
}

/// The history key for the shell: asked (unlocking the keyring if need be, making the key the
/// first time); each failure is sent (why) and it is asked again when the keyring changes
/// (unlocked, an item added, the service started again) or its prompter comes (at start the
/// keyring may ask before kestrel's prompter is on the bus). Once its prompt was dismissed the
/// keyring is not asked to unlock again: the key is then read once something else unlocks it.
/// Once the key came, nothing more.
pub fn keys() -> impl Stream<Item = Result<Key, String>> {
    crate::stream::channel(1, async |mut out| {
        let c = match crate::dbus::connect(crate::dbus::Bus::Session).await {
            Ok(c) => c,
            Err(e) => {
                let _ = out.send(Err(format!("no session bus: {e}"))).await;
                return;
            }
        };
        let watched = async {
            let keyring = crate::dbus::changes(&c, SERVICE).await?;
            let prompter = zbus::fdo::DBusProxy::new(&c)
                .await?
                .receive_name_owner_changed_with_args(&[(0, PROMPTER)])
                .await?
                .map(|_| ());
            zbus::Result::Ok(futures::stream::select(keyring, prompter))
        };
        let mut changes = match watched.await {
            Ok(s) => s,
            Err(e) => {
                let _ = out
                    .send(Err(format!("the keyring can't be watched: {e}")))
                    .await;
                return;
            }
        };
        let mut ask = Ask::FIRST;
        loop {
            match fetch_on(&c, ask).await {
                Ok(k) => {
                    if out.send(Ok(k)).await.is_ok() {
                        std::future::pending::<()>().await;
                    }
                    return;
                }
                Err(why) => {
                    if why == DISMISSED {
                        ask = Ask::AGAIN;
                    }
                    if out.send(Err(why)).await.is_err() {
                        return;
                    }
                }
            }
            if changes.next().await.is_none() {
                return;
            }
            // A burst of changes (an app storing several secrets) is one more try.
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(b: u8) -> Key {
        Key([b; 32])
    }

    #[test]
    fn sealed_content_opens_with_its_key() {
        let k = key(7);
        let sealed = seal(&k, b"123456 is your code").unwrap();
        assert!(sealed.starts_with(MAGIC));
        assert!(!sealed.windows(6).any(|w| w == b"123456"));
        assert_eq!(
            open(&k, sealed.clone()).unwrap(),
            Opened::Sealed(b"123456 is your code".to_vec())
        );
        // A fresh nonce each time: the same content never seals the same.
        assert_ne!(sealed, seal(&k, b"123456 is your code").unwrap());
        assert_eq!(
            open(&k, seal(&k, b"").unwrap()).unwrap(),
            Opened::Sealed(vec![])
        );
    }

    #[test]
    fn a_changed_file_or_another_key_does_not_open() {
        let k = key(7);
        let sealed = seal(&k, b"secret").unwrap();
        for i in MAGIC.len()..sealed.len() {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            assert!(open(&k, bad).is_err(), "byte {i} changed");
        }
        assert!(open(&key(8), sealed.clone()).is_err());
        assert!(open(&k, sealed[..sealed.len() - 1].to_vec()).is_err());
        assert!(open(&k, MAGIC.to_vec()).is_err());
    }

    #[test]
    fn a_file_without_the_magic_is_plaintext_from_before() {
        assert_eq!(
            open(&key(1), b"{\"next\":1}".to_vec()).unwrap(),
            Opened::Plain(b"{\"next\":1}".to_vec())
        );
    }

    /// Two sides of the session exchange derive the same AES key.
    #[test]
    fn both_sides_of_the_session_agree() {
        let (a, b) = (Dh::new().unwrap(), Dh::new().unwrap());
        assert_eq!(
            a.derive(&b.public_bytes()).unwrap(),
            b.derive(&a.public_bytes()).unwrap()
        );
        assert!(a.derive(&[1]).is_err());
        assert!(a.derive(&[]).is_err());
    }
}
