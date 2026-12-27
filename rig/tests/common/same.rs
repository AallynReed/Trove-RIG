use std::collections::HashSet;

use trove_rig::{Kind, Object};

/// Goes through both files side by side. Everything in the first has to be in the second.
pub fn compare(old: &Object, new: &Object, seen: &mut HashSet<(u32, u32)>) -> Result<(), String> {
    if !seen.insert((old.place().section, old.place().offset)) {
        return Ok(());
    }
    for field in &old.structure().fields {
        let name = field.name.as_deref().unwrap_or_default();
        let unused = ["Dummy", "DummyMember", "Placeholder", "NumUniqueTokenized"];
        if unused.contains(&name) || name.starts_with("ContextUID_") {
            continue;
        }
        let mut others = new.structure().fields.iter();
        let Some(other) = others.find(|f| f.name.as_deref() == Some(name)) else {
            return Err(format!("{name} is missing"));
        };
        if other.kind != field.kind || other.array_width.max(1) != field.array_width.max(1) {
            return Err(format!(
                "{name} is {:?} x {}",
                other.kind, other.array_width
            ));
        }
        let failed = |error| format!("{name}: {error}");
        match field.kind {
            Kind::Text => {
                if old.text(name).map_err(failed)? != new.text(name).map_err(failed)? {
                    return Err(format!("{name} differs"));
                }
            }
            Kind::Reference | Kind::Variant | Kind::Inline => {
                let (a, b) = (old.object(name).unwrap(), new.object(name).unwrap());
                match (a, b) {
                    (Some(a), Some(b)) => {
                        compare(&a, &b, seen).map_err(|error| format!("{name}, {error}"))?;
                    }
                    (None, None) => {}
                    (a, _) => return Err(format!("{name}: {} before", a.is_some())),
                }
            }
            Kind::Array | Kind::References => {
                let (a, b) = (old.list(name).unwrap(), new.list(name).unwrap());
                if a.len() != b.len() {
                    return Err(format!("{name} has {} and not {}", b.len(), a.len()));
                }
                for (a, b) in a.iter().zip(b.iter()) {
                    let (a, b) = (a.unwrap(), b.unwrap());
                    seen.remove(&(a.place().section, a.place().offset));
                    compare(&a, &b, seen).map_err(|error| format!("{name}, {error}"))?;
                }
            }
            Kind::Empty => {}
            Kind::F32 if field.array_width > 1 => {
                let same = match field.array_width {
                    3 => old.floats::<3>(name).unwrap() == new.floats(name).unwrap(),
                    16 => old.floats::<16>(name).unwrap() == new.floats(name).unwrap(),
                    width => return Err(format!("{name} has {width} numbers")),
                };
                if !same {
                    return Err(format!("{name} differs"));
                }
            }
            Kind::F32 => {
                let bits = |object: &Object| object.number(name).unwrap().map(f32::to_bits);
                if bits(old) != bits(new) {
                    return Err(format!("{name} differs"));
                }
            }
            _ => {
                let (a, b) = (old.integer(name).unwrap(), new.integer(name).unwrap());
                // Some files have rubbish for true.
                if a != b && !(b == 1 && name == "UseAnimEvents") {
                    return Err(format!("{name} is {b} and not {a}"));
                }
            }
        }
    }
    Ok(())
}
