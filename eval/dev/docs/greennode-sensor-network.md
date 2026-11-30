# GreenNode: A Greenhouse Sensor Network

A hobby project by Tomas Ferreira for the two greenhouses and the polytunnel at the bottom of the garden. This page documents the hardware, firmware, calibration and the problems I hit along the way, mostly so that future me can fix things when they break in February.

## Goals

- Measure air temperature, humidity and soil moisture in each growing space every five minutes.
- Run for at least a month on a single battery charge.
- Send an alert to my phone when the polytunnel drops below 4 degrees at night, so I can switch on the frost heater.

## Hardware

### Sensor nodes

There are seven nodes in total: three in the large greenhouse, two in the small one and two in the polytunnel. Each node uses:

- an ESP32-C3 SuperMini board
- an SHT45 temperature and humidity sensor on the I2C bus
- a capacitive soil moisture probe, version 2.0, read on pin GPIO3
- a single 18650 lithium cell rated at 3400 mAh, with a TP4056 charging board

The boards sit in IP65 junction boxes with a small vent cut into the bottom and covered with fly mesh. Without the vent, condensation killed two SHT45 sensors in the first autumn.

### Gateway

The gateway is a Raspberry Pi 4 in the shed, hostname pi-shed.local. It runs the Mosquitto MQTT broker on the default port 1883, a small Python service that writes readings to an InfluxDB 2.7 database, and a Grafana dashboard on port 3000.

## Firmware

The current firmware is version 2.3.1, built with ESP-IDF 5.2. Each node wakes from deep sleep, takes three readings from each sensor, sends the median over MQTT and goes back to sleep for 300 seconds. With Wi-Fi connection time included, a node is awake for about 1.9 seconds per cycle.

Battery life on version 2.3.1 is about 41 days per charge. The earlier 2.2.x releases lasted only 17 days because the Wi-Fi radio stayed on while waiting for the broker's acknowledgement.

Topics follow the pattern greennode/space/node/metric, for example greennode/polytunnel/n6/soil.

### Over-the-air updates

Nodes check for a new firmware image once a day, on the first wake-up after 03:00. The image is served from the gateway over plain HTTP on port 8070. A node only installs an update if its battery is above 3.7 volts.

## Calibration

### Soil moisture

The capacitive probes are not calibrated from the factory and vary a lot between units. For each probe, hold it in dry air and record the raw reading; on my boards it was around 3120. Then stand it in a glass of water up to the line and record that too; mine read about 1410. The firmware maps the range between those two numbers to 0 to 100 percent.

### Temperature

The SHT45 is accurate to about 0.1 degrees out of the box. I checked all seven against a reference thermometer in a bucket of water and the worst one was off by 0.3 degrees, so I apply a fixed offset in the config for node n4 only.

## Alerts

The Python service on the gateway sends a push notification through a self-hosted ntfy server when:

- any polytunnel node reads below 4 degrees,
- any greenhouse node reads above 35 degrees, which means the vents have jammed shut,
- a node has not reported for 30 minutes.

## Troubleshooting

### LED blink codes

The onboard LED blinks a code on wake if something went wrong:

- Two short blinks: Wi-Fi connection failed. The node will retry on its next wake.
- Three short blinks: the MQTT broker refused the connection. Usually the gateway has rebooted and the broker has not started yet.
- One long blink followed by two short: error E12, the SHT45 was not found on the I2C bus. Check the wiring, especially the 4.7 kilo-ohm pull-up resistors.
- Continuous fast blinking: battery below 3.3 volts. Charge it before it is damaged.

### Known problems

Node n2 sits behind the water butt and has a weak Wi-Fi signal. Moving the gateway's access point up onto the shed shelf fixed most dropouts.

In very cold weather the 18650 cells deliver much less capacity. In January 2026 the polytunnel nodes lasted only 23 days.

## Parts list and costs

The whole build, including the Raspberry Pi and seven nodes, cost about 214 pounds. The most expensive single item was the Pi itself.
