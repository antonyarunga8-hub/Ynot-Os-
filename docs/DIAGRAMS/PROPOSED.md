# Proposed architecture

> **Nothing on this page exists, unless it has a solid border.** These are ideas for later milestones, to be discussed. Each needs a decision record before it is built, and may turn out differently. What runs today is in the [current architecture](CURRENT.md).

1. [Applications and SDK](#1-applications-and-sdk): planned, M6
2. [Desktop](#2-desktop): the next steps, planned
3. [Phones and tablets](#3-phones-and-tablets): planned, M7
4. [Hardware abstraction](#4-hardware-abstraction): planned, M7
5. [Updates and recovery](#5-updates-and-recovery): planned, M8
6. [Cloud services and AI](#6-cloud-services-and-ai): research required

## 1. Applications and SDK

```mermaid
flowchart LR
    classDef planned stroke-dasharray: 5 5
    source[Source code] --> sdk[SDK with a stable interface]:::planned
    sdk --> package[Signed package]:::planned
    package --> installer[Installer checks the signature]:::planned
    installer --> store[("Writable volume")]:::planned
    store --> launcher[Launcher asks the person for rights]:::planned
    launcher -->|handles for what was allowed| app[Application]:::planned
    app --> runtime[Runtime library] --> kernel[Kernel]
```

Blocked by writable storage.

## 2. Desktop

```mermaid
flowchart TB
    classDef planned stroke-dasharray: 5 5
    desktop["Desktop: background, tiles"]
    bar["Bar with the open windows"]:::planned
    settings[Settings]:::planned
    manager[File manager]:::planned
    console[Console]
    apps[Programs with windows]
    display["Display service: frames, order, focus"]
    desktop -->|asks for a program| console
    console -->|starts| apps & settings & manager
    desktop & bar & console & apps & settings & manager --> display
```

## 3. Phones and tablets

```mermaid
flowchart TB
    classDef planned stroke-dasharray: 5 5
    subgraph shells["One shell for each kind of device"]
        desktop[Desktop]
        tablet[Tablet]:::planned
        phone[Phone]:::planned
    end
    shared["The same services, rights and application interface"]:::planned
    touch[Touch]:::planned
    power[Battery and sleep]:::planned
    radio[Wi-Fi and cellular]:::planned
    shells --> shared --> touch & power & radio
```

Blocked by ARM64, and by drivers for real devices. Cellular needs certified hardware and firmware from others: research required.

## 4. Hardware abstraction

```mermaid
flowchart TB
    classDef planned stroke-dasharray: 5 5
    core["kernel/core: the same everywhere"]
    border["Interface between the two, drawn up during the ARM64 port"]:::planned
    x86["kernel/arch/x86_64"]
    arm["kernel/arch/arm64"]:::planned
    riscv["kernel/arch/riscv64, research required"]:::planned
    core --- border
    border --- x86
    border --- arm
    border --- riscv
```

## 5. Updates and recovery

```mermaid
flowchart LR
    classDef planned stroke-dasharray: 5 5
    release[Signed release]:::planned --> updater[Updater checks the signature]:::planned
    updater --> second[("The copy that is not in use")]:::planned
    second --> loader[Boot loader checks and starts it]:::planned
    loader -->|works| keep[Stays]:::planned
    loader -->|fails| back[Starts the old copy again]:::planned
    back --> recovery["Recovery: the person decides"]:::planned
```

Needs signing keys that are kept outside the repository, writable storage and verified boot.

## 6. Cloud services and AI

```mermaid
flowchart TB
    classDef planned stroke-dasharray: 5 5
    person((Person)) -->|turns on, and can turn off| choice{Optional}:::planned
    choice --> local[AI on the device]:::planned
    choice --> sync[Encrypted synchronisation]:::planned
    sync --> server[Service chosen by the person]:::planned
    local -->|only the rights it was given| data[The person's files]:::planned
```

Research required. The [vision](../VISION.md) sets the limit: the system must be useful with no connection and no cloud service of ours.
