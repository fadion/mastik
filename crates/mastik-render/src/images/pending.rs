//! Stills decoded off the frame: a store whose codec can wake it decodes a
//! picture `prepare` finds missing on a worker, and the picture draws nothing
//! until a later `prepare` lands it. A store with no waker, as every export's
//! is, decodes on the call, so what it draws is complete.

use super::*;

/// The most stills decoded at once. A 24 MP photograph holds about 100 MB while
/// it decodes, so a document of many is decoded a few at a time.
pub(super) const DECODERS: usize = 3;

/// A still waiting for a decoder or being decoded on one; the worker fills
/// `done`, then wakes.
pub(super) struct Decoding {
    bytes: Arc<[u8]>,
    format: ImageFormat,
    done: Arc<Mutex<Option<Result<ImageData, DecodeError>>>>,
    started: bool,
    /// Until [`ImageStore::settle_opens`] waits on it.
    worker: Option<std::thread::JoinHandle<()>>,
    /// `prepare`'s clock when the document last carried it.
    touched: u64,
}

impl ImageStore {
    /// Whether `id`'s still is waiting for or being decoded off the frame, so
    /// drawing it as missing would only flash the placeholder.
    pub fn pending(&self, id: &ImageId) -> bool {
        self.decoding.contains_key(id)
    }

    /// How many stills are decoding on workers now, against [`DECODERS`].
    pub(super) fn decoders_running(&self) -> usize {
        self.decoding.values().filter(|d| d.started).count()
    }

    /// Queue `bytes` under `id` for a decode on a worker, and start it when a
    /// decoder is free. `true` when the decode is queued or in flight, so the
    /// caller must not decode it here; `false`, with no waker or no thread to
    /// be had, to decode on the call.
    pub(super) fn decode_off_frame(
        &mut self,
        id: &ImageId,
        bytes: &Arc<[u8]>,
        format: ImageFormat,
    ) -> bool {
        let Some(wake) = self.codec.as_ref().and_then(|c| c.waker()) else {
            return false;
        };
        let clock = self.clock;
        let running = self.decoders_running();
        let d = self.decoding.entry(id.clone()).or_insert_with(|| Decoding {
            bytes: Arc::clone(bytes),
            format,
            done: Arc::default(),
            started: false,
            worker: None,
            touched: clock,
        });
        d.touched = clock;
        if d.started || running >= DECODERS {
            return true;
        }
        let theirs = Arc::clone(&d.done);
        let bytes = Arc::clone(&d.bytes);
        let worker = std::thread::Builder::new()
            .name("mastik-image-decode".into())
            .spawn(move || {
                let decoded = decode(&bytes, format);
                *theirs.lock().unwrap_or_else(|e| e.into_inner()) = Some(decoded);
                wake();
            });
        match worker {
            Ok(worker) => {
                d.started = true;
                d.worker = Some(worker);
                true
            }
            Err(_) => {
                // A machine that will not start a thread decodes on the frame.
                self.decoding.remove(id);
                false
            }
        }
    }

    /// Hold the stills whose decode has landed, record those that failed, and
    /// let go of the queued ones the document stopped carrying meanwhile.
    ///
    /// A decode already started is kept until it lands, whoever carries it now:
    /// dropped, its worker would run on unowned and unbounded by [`DECODERS`],
    /// and a tab switch back would decode it again. One that lands for a
    /// document no longer shown is held as stale, for the budget to evict.
    pub(super) fn land_decoded(&mut self) {
        let clock = self.clock;
        let mut landed = Vec::new();
        self.decoding.retain(|id, d| {
            let done = d.done.lock().unwrap_or_else(|e| e.into_inner()).take();
            match done {
                Some(decoded) => {
                    let at = d.touched;
                    landed.push((id.clone(), decoded, Arc::clone(&d.bytes), d.format, at));
                    false
                }
                None => d.started || d.touched == clock,
            }
        });
        for (id, decoded, bytes, format, touched) in landed {
            match decoded {
                Ok(data) if touched != clock => {
                    if !self.entries.contains_key(&id) {
                        self.adopt(&id, data);
                        if let Some(e) = self.entries.get_mut(&id) {
                            e.touched = touched;
                        }
                    }
                }
                Ok(data) => {
                    self.adopt(&id, data);
                    // A moving GIF's frames, as `prepare` would read them next.
                    self.ensure(&id, &bytes, Some(&bytes), format);
                }
                Err(e) => {
                    self.failed.insert(id, e);
                    self.generation += 1;
                }
            }
        }
    }

    /// Finish every still queued or decoding off the frame: wait for those in
    /// flight and decode the queued ones here.
    pub(super) fn settle_decodes(&mut self) {
        for d in self.decoding.values_mut() {
            if let Some(worker) = d.worker.take() {
                let _ = worker.join();
            } else if !d.started {
                *d.done.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(decode(&d.bytes, d.format));
            }
        }
        self.land_decoded();
    }
}
