// --- Adaptive Jitter Buffer & State Interpolation ---

use std::collections::VecDeque;

use super::protocol::PlayerStatePacket;

const MAX_SAMPLES: usize = 8;
const SNAP_DISTANCE_M: f32 = 35.0;
const MAX_EXTRAPOLATE_S: f32 = 0.20;

#[derive(Clone, Copy, Debug)]
struct Sample {
    local_rx_ms: u32,
    pkt: PlayerStatePacket,
}

#[derive(Debug, Default)]
pub struct InterpBuffer {
    samples: VecDeque<Sample>,
    last_seq: Option<u32>,
    last_arrival_ms: Option<u32>,
    last_transit_diff: Option<i64>,
    jitter_ms: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct InterpolatedPeer {
    pub pkt: PlayerStatePacket,
    pub jitter_ms: f32,
}

impl InterpBuffer {
    pub fn push(&mut self, local_rx_ms: u32, pkt: PlayerStatePacket) {
        if let Some(prev_seq) = self.last_seq {
            let delta = pkt.seq.wrapping_sub(prev_seq);
            if delta == 0 || delta > 0x8000_0000 {
                return;
            }
        }
        self.last_seq = Some(pkt.seq);

        if let Some(prev_rx) = self.last_arrival_ms {
            let transit = i64::from(local_rx_ms) - i64::from(pkt.time_ms);
            if let Some(prev_transit) = self.last_transit_diff {
                let d = (transit - prev_transit).unsigned_abs() as f32;
                self.jitter_ms += (d - self.jitter_ms) / 16.0;
            }
            self.last_transit_diff = Some(transit);
            let _ = prev_rx;
        }
        self.last_arrival_ms = Some(local_rx_ms);

        self.samples.push_back(Sample { local_rx_ms, pkt });
        while self.samples.len() > MAX_SAMPLES {
            self.samples.pop_front();
        }
    }

    pub fn jitter_ms(&self) -> f32 {
        self.jitter_ms
    }

    pub fn interp_delay_ms(&self) -> f32 {
        (55.0 + self.jitter_ms * 1.5).clamp(45.0, 160.0)
    }

    pub fn sample(&self, now_ms: u32) -> Option<InterpolatedPeer> {
        let latest = self.samples.back()?;
        let render_at = now_ms as f32 - self.interp_delay_ms();

        // Find straddling pair in local arrival timeline.
        for pair in self.samples.make_contiguous_view() {
            let (a, b) = pair;
            let t0 = a.local_rx_ms as f32;
            let t1 = b.local_rx_ms as f32;
            if render_at >= t0 && render_at <= t1 && t1 > t0 {
                let alpha = ((render_at - t0) / (t1 - t0)).clamp(0.0, 1.0);
                let dist = dist3(a.pkt.pos, b.pkt.pos);
                let out = if dist > SNAP_DISTANCE_M {
                    b.pkt
                } else {
                    lerp_state(&a.pkt, &b.pkt, alpha)
                };
                return Some(InterpolatedPeer { pkt: out, jitter_ms: self.jitter_ms });
            }
        }

        // Before oldest or past newest sample: extrapolate conservatively from latest.
        if render_at < self.samples.front()?.local_rx_ms as f32 {
            return Some(InterpolatedPeer {
                pkt: self.samples.front()?.pkt,
                jitter_ms: self.jitter_ms,
            });
        }
        let dt_s = ((render_at - latest.local_rx_ms as f32) / 1000.0).clamp(0.0, MAX_EXTRAPOLATE_S);
        let mut ext = latest.pkt;
        for i in 0..3 {
            ext.pos[i] += ext.vel[i] * dt_s;
            ext.veh_pos[i] += ext.veh_vel[i] * dt_s;
        }
        Some(InterpolatedPeer { pkt: ext, jitter_ms: self.jitter_ms })
    }
}

trait PairView<T> {
    fn make_contiguous_view(&self) -> Vec<(&T, &T)>;
}

impl<T> PairView<T> for VecDeque<T> {
    fn make_contiguous_view(&self) -> Vec<(&T, &T)> {
        let mut v = Vec::with_capacity(self.len().saturating_sub(1));
        for i in 0..self.len().saturating_sub(1) {
            v.push((&self[i], &self[i + 1]));
        }
        v
    }
}

fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dz = b[2] - a[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn lerp_rad(a: f32, b: f32, t: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let diff = ((b - a + std::f32::consts::PI).rem_euclid(tau)) - std::f32::consts::PI;
    (a + diff * t).rem_euclid(tau)
}

fn lerp_deg3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let wrap = |x: f32, y: f32| {
        let diff = ((y - x + 180.0).rem_euclid(360.0)) - 180.0;
        x + diff * t
    };
    [wrap(a[0], b[0]), wrap(a[1], b[1]), wrap(a[2], b[2])]
}

fn lerp_state(a: &PlayerStatePacket, b: &PlayerStatePacket, t: f32) -> PlayerStatePacket {
    PlayerStatePacket {
        slot: b.slot,
        seq: b.seq,
        time_ms: b.time_ms,
        pos: lerp3(a.pos, b.pos, t),
        vel: lerp3(a.vel, b.vel, t),
        heading: lerp_rad(a.heading, b.heading, t),
        health: b.health,
        flags: b.flags,
        ped_model: b.ped_model,
        weapon_hash: b.weapon_hash,
        veh_model: b.veh_model,
        veh_pos: lerp3(a.veh_pos, b.veh_pos, t),
        veh_rot: lerp_deg3(a.veh_rot, b.veh_rot, t),
        veh_vel: lerp3(a.veh_vel, b.veh_vel, t),
        seat: b.seat,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkt(seq: u32, ms: u32, x: f32, h: f32) -> PlayerStatePacket {
        PlayerStatePacket {
            slot: 1,
            seq,
            time_ms: ms,
            pos: [x, 0.0, 5.0],
            vel: [10.0, 0.0, 0.0],
            heading: h,
            health: 200,
            ..Default::default()
        }
    }

    #[test]
    fn interpolates_position_and_shortest_heading_arc() {
        let mut buf = InterpBuffer::default();
        buf.push(100, pkt(1, 100, 0.0, 6.20));
        buf.push(140, pkt(2, 140, 4.0, 0.08));
        let mid = buf.sample(175).expect("midpoint sample");
        // render_at = 175 - 55 = 120 => t = 0.5 between 100 and 140
        assert!((mid.pkt.pos[0] - 2.0).abs() < 0.05);
        assert!(mid.pkt.heading < 0.1 || mid.pkt.heading > 6.15);
    }

    #[test]
    fn snaps_across_large_teleport_jumps() {
        let mut buf = InterpBuffer::default();
        buf.push(100, pkt(1, 100, 0.0, 0.0));
        buf.push(140, pkt(2, 140, 200.0, 0.0));
        let mid = buf.sample(175).expect("snap sample");
        assert!((mid.pkt.pos[0] - 200.0).abs() < 0.001);
    }
}
