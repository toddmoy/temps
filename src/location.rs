//! Finds where we are by asking the Starlink dish, which has its own GPS. This
//! needs "Allow access on local network" turned on in the Starlink app, under
//! Settings > Advanced > Debug Data > Starlink Location.

use std::time::Duration;

use anyhow::{Context, Result};

use crate::crag::Crag;

const DISH: &str = "http://192.168.100.1:9201/SpaceX.API.Device.Device/Handle";
/// A gRPC-Web frame: flag, four-byte length, then an empty message in field 1017.
const GET_LOCATION: [u8; 8] = [0, 0, 0, 0, 3, 0xca, 0x3f, 0];
const LOCATION_FIELD: u64 = 1017;

pub fn locate() -> Result<Crag> {
    let reply = ureq::post(DISH)
        .config()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .header("content-type", "application/grpc-web+proto")
        .header("x-grpc-web", "1")
        .send(&GET_LOCATION[..])?
        .body_mut()
        .read_to_vec()?;
    let (lat, lng) = parse(&reply).context("the dish is not sharing its location")?;
    Ok(Crag {
        id: "here".into(),
        name: "Here".into(),
        area: String::new(),
        lat,
        lng,
        sport: 0,
        bouldering: 0,
        climbs: 0,
    })
}

fn parse(reply: &[u8]) -> Option<(f64, f64)> {
    let (header, rest) = reply.split_at_checked(5)?;
    if header[0] != 0 {
        return None;
    }
    let length = u32::from_be_bytes(header[1..].try_into().ok()?) as usize;
    let position = field(field(rest.get(..length)?, LOCATION_FIELD)?, 1)?;
    let degrees = |number| {
        Some(f64::from_le_bytes(
            field(position, number)?.try_into().ok()?,
        ))
    };
    let (lat, lng) = (degrees(1)?, degrees(2)?);
    let real = lat.abs() <= 90.0 && lng.abs() <= 180.0 && (lat, lng) != (0.0, 0.0);
    real.then_some((lat, lng))
}

/// Contents of one field in a protobuf message.
fn field(mut message: &[u8], wanted: u64) -> Option<&[u8]> {
    while !message.is_empty() {
        let key = varint(&mut message)?;
        let length = match key & 7 {
            0 => {
                varint(&mut message)?;
                0
            }
            1 => 8,
            2 => usize::try_from(varint(&mut message)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (value, rest) = message.split_at_checked(length)?;
        if key >> 3 == wanted {
            return Some(value);
        }
        message = rest;
    }
    None
}

fn varint(message: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = message.split_first()?;
        *message = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

/// Straight-line distance.
pub fn miles(a: &Crag, b: &Crag) -> f64 {
    let (lat_a, lat_b) = (a.lat.to_radians(), b.lat.to_radians());
    let half_lat = (lat_b - lat_a) / 2.0;
    let half_lng = (b.lng - a.lng).to_radians() / 2.0;
    let h = half_lat.sin().powi(2) + lat_a.cos() * lat_b.cos() * half_lng.sin().powi(2);
    2.0 * 3958.8 * h.sqrt().asin()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_dish_position() {
        let mut position = vec![0x09];
        position.extend(40.015_f64.to_le_bytes());
        position.push(0x11);
        position.extend((-105.2705_f64).to_le_bytes());
        let mut location = vec![0x0a, position.len() as u8];
        location.extend(position);
        // An API version field comes first and should be skipped.
        let mut message = vec![0x18, 0x96, 0x01, 0xca, 0x3f, location.len() as u8];
        message.extend(location);
        let mut reply = vec![0, 0, 0, 0, message.len() as u8];
        reply.extend(message);
        reply.extend(b"\x80\0\0\0\x0fgrpc-status: 0\n");

        assert_eq!(parse(&reply), Some((40.015, -105.2705)));
        assert_eq!(parse(&reply[..20]), None);
        assert_eq!(parse(&[]), None);
    }

    #[test]
    fn measures_boulder_to_shelf_road() {
        let at = |lat, lng| Crag {
            id: String::new(),
            name: String::new(),
            area: String::new(),
            lat,
            lng,
            sport: 0,
            bouldering: 0,
            climbs: 0,
        };
        let distance = miles(&at(40.015, -105.2705), &at(38.6346, -105.2228));
        assert!((distance - 95.4).abs() < 0.5, "{distance}");
    }
}
