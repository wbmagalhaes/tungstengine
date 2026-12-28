use super::{BitReader, BitWriter, EntityIds, Foresight, NetError, NetValue};

pub trait Multiplayer: NetValue + 'static {
    type Smooth: NetValue + Copy + 'static;

    const FIELDS: usize;

    const SHAPE: &'static str;

    const PREDICTS: bool = false;

    const SLOTS: &'static [&'static str] = &[];

    const SAVED: &'static [usize] = &[];

    fn blank(_slot: usize, _w: &mut BitWriter) -> bool {
        false
    }

    fn build(smooth: &Self::Smooth, fields: &Slots) -> Result<Self, NetError>;

    fn write_field(&self, field: usize, w: &mut BitWriter);

    fn read_field(&mut self, field: usize, r: &mut BitReader) -> Result<(), NetError>;

    fn smooth(&self) -> Self::Smooth;

    fn blend(&mut self, from: &Self::Smooth, to: &Self::Smooth, t: f32);

    fn predict(&mut self, _shown: &Self::Smooth, _foresight: &Foresight<Self::Smooth>) {}
}

pub struct Slots<'a> {
    fields: &'a [&'a [u8]],
    ids: &'a EntityIds,
}

impl<'a> Slots<'a> {
    pub fn new(fields: &'a [&'a [u8]], ids: &'a EntityIds) -> Self {
        Slots { fields, ids }
    }

    pub fn field<T: NetValue>(&self, field: usize) -> Result<T, NetError> {
        let bytes = self.fields.get(field).ok_or(NetError::InvalidData)?;
        T::read(&mut BitReader::new(bytes, self.ids))
    }
}
