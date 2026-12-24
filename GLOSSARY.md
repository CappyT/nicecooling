# nicecooling

nicecooling controls the cooling of one Linux desktop: the fans and the pump on the motherboard, and the Aqua Computer LEAKSHIELD on the water loop.

## Devices

**Loop**:
One water circuit: its Pump channels, its flow sensor, its water temperature sensor and, when present, its Leakshield.
_Avoid_: circuit, system

**Leakshield**:
The Aqua Computer LEAKSHIELD on the reservoir. It keeps the loop under negative pressure and detects leaks.
_Avoid_: LS, leak shield

**Board**:
A motherboard, with its Super I/O chip and its embedded controller. The reference Board is the ASUS ROG CROSSHAIR VIII DARK HERO.
_Avoid_: mainboard, mobo

**Board file**:
The list of Channel and sensor names for one Board model.

## Leakshield operation

**Mode**:
The persistent operating state of the Leakshield: SHIELD, MONITOR or RELEASE.
_Avoid_: state, status

**Action**:
A temporary Leakshield procedure: Test, Measure fill level, Deaerate or Refill. When it ends, the Leakshield goes back to its Mode. The term never names an alarm response.
_Avoid_: task, job

**Warning**:
An event that signals a possible problem before it becomes an Alarm. The Leakshield and nicecooling both raise Warnings.

**Alarm**:
An event that signals a leak, a low fill level, a stopped pump, an unreachable Leakshield or a device fault. The Leakshield and nicecooling both raise Alarms.

**Alarm response**:
What nicecooling does for a Warning or an Alarm: none, notify, or poweroff after a delay.
_Avoid_: alarm action

**Device response**:
What the Leakshield itself does for one of its Warnings or Alarms: sound, light, a short or long press on its signal output, or a key sequence through its keyboard interface.
_Avoid_: device action

**Feed**:
The pump speed and the flow that the host sends to the Leakshield, so that it can compute the pressure of the loop.
_Avoid_: user-provided values

**Feed message**:
The message on the bulk endpoint of the Leakshield that carries the Feed. It has 16 slots: slot 0 is the pump speed, slot 1 is the flow, slots 2 and 3 are spare, and slots 4 to 15 are the 12 Software sensors.

**Software sensor**:
One of the 12 Leakshield slots (Feed message slots 4 to 15) that the host fills with a value, for display pages or lighting.

**Verified field**:
A Leakshield setting that aquasuite's code defines and that the registry marks as verified for the device model and firmware version: by a plausible read on the fixtures for a low-risk field, by a Verification write for a Safety field.

**Safety field**:
A Leakshield setting that affects the leak protection: Mode, pressure, reservoir, pump, alarms and standby behavior.

**Verification write**:
A supervised test during development that writes a known value to one field of the reference Leakshield, reads back the device settings, checks that only the expected bytes changed, and restores the previous value. The app has no control for it.

**Leakshield slot**:
One of four numbered places, 1 to 4, that hold the Leakshield settings (the stored report 3 and the display assets) of one Leakshield. The slot number is the device profile number: report 1 `active_profile` and report 3 `device_profile`. Each Profile references one slot, and Profiles with the same slot share its settings. A Profile activation writes the Leakshield only when the slot number differs from the number of the device.

## Fan control

**Channel**:
One fan or pump output of the Board, with its speed reading and its Duty.
_Avoid_: header, port, pwm

**Duty**:
The output level of a Channel, in percent.
_Avoid_: pwm value, speed

**Fixed Duty**:
A Duty that the user sets on a Channel that has no Curve.

**Curve**:
A mapping from one Input to the Duty of one Channel.

**Input**:
The sensor that a Curve reads: a measured sensor, a Derived sensor or a Graph sensor.

**Derived sensor**:
A sensor that nicecooling computes from other sensors: a maximum, a mean or a difference such as water-to-air delta T.

**Calibration table**:
The list of points that converts the raw pulse rate of a flow sensor to a flow in L/h.

**Hardware curve**:
The 5-point curve stored in the Super I/O chip, which the chip applies without the host.
_Avoid_: Smart Fan, BIOS curve

**BIOS snapshot**:
The fan settings of all Channels, Hardware curves included, as the Board had them before nicecooling took control.

**Pump channel**:
The Channel that drives the loop pump.

**Pump floor**:
The minimum Duty of the Pump channel. No Curve goes below it.

## Profiles

**Profile**:
A named set of Curves and one Leakshield slot that becomes active as one unit. It has no Leakshield settings of its own: it uses those of its slot.
_Avoid_: preset, scene

**Default Profile**:
The Profile that always exists and cannot be deleted. It has Leakshield slot 1. It is active when no Rule group wins and no manual activation exists.

**Profile rule**:
One condition of a Rule group. It is a sensor comparison with a hold time, a list of process names, weekdays with a time window, or an interval timer.

**Rule group**:
An ordered set of Profile rules with a target Profile. A group holds when all its rules hold. The first holding group activates its Profile, and the Default Profile is active when no group holds.

**Rule delay**:
The time a Rule group must hold before it activates its Profile.

**Profile dwell**:
The minimum time a Profile that a Rule group activated stays active.

**Immediate switching**:
The user option that removes the Rule delay and the Profile dwell, so that every Rule group change applies at once.

## Graphs

**Graph**:
A named set of nodes and connections that the app evaluates once per second.

**Node, pin, connection**:
A node is one step of a Graph. It has input pins and at most one output pin. A connection joins an output pin to an input pin.

**End node**:
The node where a Graph ends: a sensor end node or a response end node.

**Graph sensor**:
The sensor that a Graph with a sensor end node gives. The app computes it and sends its value to the daemon.

**Graph response**:
What a Graph with a response end node does when its input becomes true: a notification, a command, a message, a power call. The term never names an Alarm response or a Device response.
_Avoid_: graph action

**Response pause**:
The state in which no Graph response runs, after three poweroff or reboot responses in a row.

**Graph sensor values**:
The numbers of the Graph sensors that the app sends to the daemon once per second. The term Feed stays for the Leakshield.

## Dashboards

**Dashboard**:
A page that the user builds from Tiles. It has a name and an ordered list of Tiles.
_Avoid_: page, user page, overview page

**Tile**:
One box of a Dashboard: a value, a gauge, a bar, a chart or a text. It has a place and a size on the grid.
_Avoid_: widget, item, card

**Tile limit**:
A warning limit or an alarm limit that the user sets on a Tile. It colors the Tile. It is not an Alarm and has no alarm response.

**Edit mode**:
The state of the Dashboards screen in which the user adds, removes, moves and resizes Tiles.

## History

**Series**:
The recorded values of one sensor or one Channel.

**Sample**:
One value of a Series at one second.

**Minute row**:
The mean, the minimum and the maximum of the Samples of one Series in one minute.

**Sample period**:
The time that the Samples stay in the store: 24 hours, 48 hours, 7 days or 30 days.

**Minute period**:
The time that the Minute rows stay in the store: 30 days, 90 days, 1 year, 2 years or 5 years.

**View**:
A saved chart setup of the History screen: a name, the Series, the range length, the style of each Series and the axis limits per unit. It holds no data.
_Avoid_: chart profile, preset, layout

**Note**:
A text that the user puts at a time of the history. Every chart of the History screen that shows that time draws it.
_Avoid_: annotation, marker
