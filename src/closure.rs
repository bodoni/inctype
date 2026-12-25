use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use opentype::Builder;
use opentype::tables::glyph::substitution::Type;
use opentype::tables::{ColorGlyphs, GlyphSubstitution};
use truetype::tables::character_mapping::encoding;
use truetype::tables::{CharacterMapping, FontHeader, GlyphData, GlyphMapping, MaximumProfile};
use truetype::{GlyphID, Tag};

use crate::Result;
use crate::builder;
use crate::definition::{DEFAULT_FEATURE_TAGS, Definition};

// The tables needed for computing the glyphs of a subset definition.
pub struct Closure {
    pub glyph_count: usize,
    pub mapping: HashMap<u32, GlyphID>,
    pub variations: HashMap<(u32, u32), GlyphID>,
    pub gsub: Option<GlyphSubstitution>,
    pub feature_tags: BTreeSet<Tag>,
    pub colr: Option<ColorGlyphs>,
    pub glyf: Option<GlyphData>,
    // The lookups of GSUB by feature tags, which are found once.
    lookup_indices: RefCell<BTreeMap<BTreeSet<Tag>, Rc<BTreeSet<u16>>>>,
}

impl Closure {
    pub fn read(font: &Builder) -> Result<Self> {
        let head = builder::take::<FontHeader>(font)?;
        let maxp = builder::take::<MaximumProfile>(font)?;
        let cmap = match font.take::<CharacterMapping>()? {
            Some(value) => value,
            _ => raise!("found no character-to-glyph mapping"),
        };
        let variations = cmap
            .records
            .iter()
            .find_map(|record| match &*record.encoding {
                encoding::Record::Format14(encoding) => Some(encoding.mapping::<u32>()),
                _ => None,
            })
            .unwrap_or_default();
        let glyf = match font.take_given::<GlyphMapping, _>((&head, &maxp))? {
            Some(ref loca) => font.take_given::<GlyphData, _>(loca)?,
            _ => None,
        };
        Ok(Self {
            glyph_count: maxp.glyph_count(),
            mapping: cmap.select()?.mapping::<u32>()?,
            variations,
            gsub: font.take()?,
            feature_tags: DEFAULT_FEATURE_TAGS.into_iter().collect(),
            colr: font.take()?,
            glyf,
            lookup_indices: Default::default(),
        })
    }

    // Return the definition that has the code points of the font, including those of the
    // variation sequences, that are not in the definition given and is the same otherwise.
    pub fn complement(&self, definition: &Definition) -> Definition {
        let code_points = self
            .mapping
            .keys()
            .copied()
            .chain(
                self.variations
                    .keys()
                    .flat_map(|(code_point, selector)| [*code_point, *selector]),
            )
            .filter(|code_point| !definition.code_points.contains(code_point))
            .collect();
        Definition {
            code_points,
            ..definition.clone()
        }
    }

    // Return the feature tags of GSUB that are neither the default ones nor among those of the
    // definitions given.
    pub fn optional_feature_tags<'l, T>(&self, definitions: T) -> BTreeSet<Tag>
    where
        T: IntoIterator<Item = &'l Definition>,
    {
        let table = match self.gsub {
            Some(ref table) => table,
            _ => return Default::default(),
        };
        let mut feature_tags = self.feature_tags.clone();
        for definition in definitions {
            feature_tags.extend(definition.feature_tags.iter().copied());
        }
        table
            .features()
            .headers
            .iter()
            .map(|header| header.tag)
            .filter(|tag| !feature_tags.contains(tag))
            .collect()
    }

    // Return the glyphs of each ligature of GSUB given the default features and those of the
    // definition, without the one that the ligature gives. These and the variation sequences are
    // all that needs several glyphs or code points at once when computing the glyphs of a
    // definition; the rest goes from a single one.
    pub fn ligatures(&self, definition: &Definition) -> Vec<Vec<GlyphID>> {
        fn visit(table: &Type, values: &mut Vec<Vec<GlyphID>>) {
            match table {
                Type::LigatureSubstitution(table) => {
                    for (glyph_id, index) in table.coverage.iter() {
                        let records = match table.records.get(index as usize) {
                            Some(records) => records,
                            _ => continue,
                        };
                        values.extend(records.records.iter().map(|record| {
                            std::iter::once(glyph_id)
                                .chain(record.glyph_ids.iter().copied())
                                .collect()
                        }));
                    }
                }
                Type::ExtensionSubstitution(table) => visit(&table.table, values),
                _ => {}
            }
        }

        let mut values = vec![];
        if let (Some(table), Some(lookup_indices)) = (&self.gsub, self.lookup_indices(definition)) {
            for index in lookup_indices.iter() {
                if let Some(record) = table.lookups().records.get(*index as usize) {
                    record
                        .tables
                        .iter()
                        .for_each(|table| visit(table, &mut values));
                }
            }
        }
        values
    }

    // Return the glyphs of the code points, including the variation sequences, closed over GSUB
    // given the default features and those of the definition, COLR, and composite glyphs.
    pub fn glyphs(&self, definition: &Definition) -> Result<BTreeSet<GlyphID>> {
        let mut glyph_ids = BTreeSet::from([0]);
        for code_point in definition.code_points.iter() {
            if let Some(glyph_id) = self.mapping.get(code_point) {
                glyph_ids.insert(*glyph_id);
            }
        }
        for ((code_point, selector), glyph_id) in self.variations.iter() {
            if definition.code_points.contains(code_point)
                && definition.code_points.contains(selector)
            {
                glyph_ids.insert(*glyph_id);
            }
        }
        let lookup_indices = self.lookup_indices(definition);
        loop {
            let mut next = glyph_ids.clone();
            if let (Some(table), Some(lookup_indices)) = (&self.gsub, &lookup_indices) {
                next = table.closure_with(&next, lookup_indices);
            }
            if let Some(ref table) = self.colr {
                next = table.closure(&next);
            }
            if let Some(ref table) = self.glyf {
                next = table.closure(&next);
            }
            if next == glyph_ids {
                break;
            }
            glyph_ids = next;
        }
        if glyph_ids
            .iter()
            .any(|glyph_id| *glyph_id as usize >= self.glyph_count)
        {
            raise!("found a glyph beyond the maximum profile");
        }
        Ok(glyph_ids)
    }

    // Return the lookups of GSUB given the default features and those of the definition, which
    // are found once per set of feature tags.
    fn lookup_indices(&self, definition: &Definition) -> Option<Rc<BTreeSet<u16>>> {
        let table = self.gsub.as_ref()?;
        let mut feature_tags = self.feature_tags.clone();
        feature_tags.extend(definition.feature_tags.iter().copied());
        let mut lookup_indices = self.lookup_indices.borrow_mut();
        let lookup_indices = lookup_indices
            .entry(feature_tags)
            .or_insert_with_key(|feature_tags| Rc::new(table.lookup_indices(feature_tags)));
        Some(lookup_indices.clone())
    }
}
