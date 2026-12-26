//! CoreS3 internal bus and display. See https://docs.m5stack.com/en/core/CoreS3
use esp_hal::{
    Blocking,
    i2c::master::{Config, I2c},
    peripherals::{GPIO11, GPIO12, I2C0},
    time::Rate,
};

pub mod audio;
pub mod display;
pub mod power;
pub mod sd;
pub mod touch;

pub type Bus = I2c<'static, Blocking>;

pub fn bus(port: I2C0<'static>, sda: GPIO12<'static>, scl: GPIO11<'static>) -> Bus {
    I2c::new(port, Config::default().with_frequency(Rate::from_khz(400)))
        .expect("CoreS3 I2C")
        .with_sda(sda)
        .with_scl(scl)
}
