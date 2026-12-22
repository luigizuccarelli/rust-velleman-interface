use hidapi::{HidApi, HidDevice, HidError};
use std::thread;
use std::time::Duration;

const VELLEMAN_VID: u16 = 0x10CF;
const BASE_PID: u16 = 0x5500;

// Command bytes for the 8-byte output packet
const CMD_RESET: u8 = 0x00;
const CMD_SET_DEBOUNCE_1: u8 = 0x01;
const CMD_SET_DEBOUNCE_2: u8 = 0x02;
const CMD_RESET_COUNTER_1: u8 = 0x03;
const CMD_RESET_COUNTER_2: u8 = 0x04;
const CMD_SET_OUTPUTS: u8 = 0x05;

#[derive(Debug, Clone, Copy)]
pub struct InputState {
    /// Bitmask of the 5 digital switch inputs (Bit 0 = I1 ... Bit 4 = I5)
    pub digital_inputs: u8,
    /// Analog input 1 (0–255)
    pub analog_1: u8,
    /// Analog input 2 (0–255)
    pub analog_2: u8,
    /// 16-bit pulse counter on Input 1
    pub counter_1: u16,
    /// 16-bit pulse counter on Input 2
    pub counter_2: u16,
}

impl InputState {
    /// Helper to check if switch 1..=5 is pressed
    pub fn is_switch_pressed(&self, channel: u8) -> bool {
        if (1..=5).contains(&channel) {
            (self.digital_inputs & (1 << (channel - 1))) != 0
        } else {
            false
        }
    }
}

pub struct P8055 {
    device: HidDevice,
    digital_out: u8,
    analog_out_1: u8,
    analog_out_2: u8,
}

impl P8055 {
    /// Connect to board address 0..=3 (set via SK5/SK6 jumpers on the PCB)
    pub fn open(address: u8) -> Result<Self, HidError> {
        if address > 3 {
            return Err(HidError::HidApiError {
                message: "Board address must be between 0 and 3".into(),
            });
        }

        let api = HidApi::new()?;
        let pid = BASE_PID + address as u16;
        let device = api.open(VELLEMAN_VID, pid)?;

        let mut board = Self {
            device,
            digital_out: 0,
            analog_out_1: 0,
            analog_out_2: 0,
        };

        board.reset()?;
        Ok(board)
    }

    /// Sends an 8-byte payload prefixed with Report ID 0x00
    fn send_packet(&self, payload: [u8; 8]) -> Result<(), HidError> {
        let mut buf = [0u8; 9];
        buf[0] = 0x00; // HID Report ID
        buf[1..9].copy_from_slice(&payload);
        self.device.write(&buf)?;
        Ok(())
    }

    /// Resets the board state
    pub fn reset(&mut self) -> Result<(), HidError> {
        self.digital_out = 0;
        self.analog_out_1 = 0;
        self.analog_out_2 = 0;
        self.send_packet([CMD_RESET, 0, 0, 0, 0, 0, 0, 0])
    }

    /// Pushes current digital (LED) and analog output states to the board
    fn sync_outputs(&self) -> Result<(), HidError> {
        self.send_packet([
            CMD_SET_OUTPUTS,
            self.digital_out,
            self.analog_out_1,
            self.analog_out_2,
            0,
            0,
            0,
            0,
        ])
    }

    /// Set all 8 digital LED outputs at once using a bitmask (0x00 to 0xFF)
    pub fn write_all_digital(&mut self, mask: u8) -> Result<(), HidError> {
        self.digital_out = mask;
        self.sync_outputs()
    }

    /// Turn a single LED output (1..=8) ON or OFF
    pub fn set_digital_channel(&mut self, channel: u8, state: bool) -> Result<(), HidError> {
        if !(1..=8).contains(&channel) {
            return Ok(());
        }
        let bit = 1 << (channel - 1);
        if state {
            self.digital_out |= bit;
        } else {
            self.digital_out &= !bit;
        }
        self.sync_outputs()
    }

    /// Set PWM analog outputs (0..=255)
    pub fn set_analog(&mut self, ch1: u8, ch2: u8) -> Result<(), HidError> {
        self.analog_out_1 = ch1;
        self.analog_out_2 = ch2;
        self.sync_outputs()
    }

    /// Reset pulse counter 1 or 2
    pub fn reset_counter(&self, counter: u8) -> Result<(), HidError> {
        match counter {
            1 => self.send_packet([CMD_RESET_COUNTER_1, 0, 0, 0, 0, 0, 0, 0]),
            2 => self.send_packet([CMD_RESET_COUNTER_2, 0, 0, 0, 0, 0, 0, 0]),
            _ => Ok(()),
        }
    }

    /// Reads the latest 8-byte status packet from the board
    pub fn read_inputs(&self) -> Result<InputState, HidError> {
        let mut buf = [0u8; 8];
        // Read with a 100ms timeout (the board transmits every ~10ms)
        let bytes_read = self.device.read_timeout(&mut buf, 100)?;
        if bytes_read < 8 {
            return Err(HidError::HidApiError {
                message: "Incomplete packet received from P8055".into(),
            });
        }

        // Velleman scrambles the 5 digital input bits across byte 0:
        // Bit 4 = I1, Bit 5 = I2, Bit 0 = I3, Bit 6 = I4, Bit 7 = I5
        let raw_din = buf[0];
        let digital_inputs = ((raw_din >> 4) & 0x03) // I1 & I2 -> bits 0, 1
            | ((raw_din << 2) & 0x04)                // I3      -> bit 2
            | ((raw_din >> 3) & 0x18); // I4 & I5 -> bits 3, 4

        let counter_1 = u16::from_le_bytes([buf[4], buf[5]]);
        let counter_2 = u16::from_le_bytes([buf[6], buf[7]]);

        Ok(InputState {
            digital_inputs,
            analog_1: buf[2],
            analog_2: buf[3],
            counter_1,
            counter_2,
        })
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Address 0 is default when both SK5 and SK6 jumpers are installed
    let mut board = P8055::open(0)?;
    println!("Connected to Velleman P8055!");

    // Quick LED sweep on startup
    for led in 1..=8 {
        board.set_digital_channel(led, true)?;
        thread::sleep(Duration::from_millis(60));
        board.set_digital_channel(led, false)?;
    }

    println!("Reading switches (Press Ctrl+C to exit)...");
    loop {
        let state = board.read_inputs()?;

        // Mirror the 5 input switches onto the first 5 output LEDs
        board.write_all_digital(state.digital_inputs)?;

        println!(
            "Switches: {:05b} | A1: {:3} | A2: {:3} | Cnt1: {}",
            state.digital_inputs, state.analog_1, state.analog_2, state.counter_1
        );

        thread::sleep(Duration::from_millis(50));
    }
}
