//! Platform-independent models and logic for Poni.
//!
//! Everything here is pure Rust with no OS calls so it can be unit-tested on
//! any machine. The Windows crate (`poni`) owns all I/O and rendering and
//! feeds clocks/dates into these types. Some modules use `std` I/O, which
//! still runs anywhere: `store` (the JSON files), `phonedrop` and `phonelink`
//! (their small web servers), so the tests can drive them over real sockets.
//! The one OS call is in `listen`: ending a server's wait for connections.

pub mod addons;
pub mod agent_activity;
pub mod agent_live;
pub mod agent_words;
pub mod agenda;
pub mod ambient;
pub mod applemusic;
pub mod artlight;
pub mod astro;
pub mod caffeine;
pub mod cliphistory;
pub mod code_today;
pub mod codes;
pub mod callink;
pub mod datetime;
pub mod discover;
pub mod downloads;
pub mod frames;
pub mod fling;
pub mod frametime;
pub mod geom;
pub mod glass;
pub mod hdr;
pub mod health;
pub mod ics;
pub mod phone_folder;
pub mod look;
pub mod listen;
pub mod lrc;
pub mod lrclib;
pub mod mail;
pub mod mediaremote;
pub mod meeting;
pub mod mini;
pub mod music;
pub mod notifications;
pub mod nowplaying;
pub mod peek;
pub mod phonedrop;
pub mod phonelink;
pub mod planner;
pub mod player;
pub mod places;
pub mod pomodoro;
pub mod power;
pub mod profile;
pub mod radio;
pub mod recorder;
pub mod romanize;
pub mod screentime;
pub mod script;
pub mod settings;
pub mod sha256;
pub mod shelf;
pub mod sky;
pub mod spot;
pub mod spring;
pub mod store;
pub mod svgpath;
pub mod sysmon;
pub mod timeline;
pub mod todo;
pub mod ttml;
pub mod update;
pub mod urlenc;
pub mod voice;
pub mod weather;
pub mod ytdlp;
pub mod ytdlp_info;
pub mod ytdlp_partial;
