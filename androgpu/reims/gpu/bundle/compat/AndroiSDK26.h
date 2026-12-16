// SPDX-License-Identifier: GPL-3.0-or-later
// Androi: lets reims-vgpu's bundle build with the iOS 26 SDK (GitHub's macOS runners have no
// Xcode 27). It declares the iOS 27 Metal names the bundle mentions. Every use is behind
// respondsToSelector: or a method iOS 18 never calls, so nothing here runs on the phone.
#ifndef ANDROI_SDK26_H_
#define ANDROI_SDK26_H_
#import <Metal/Metal.h>
#ifndef __IPHONE_27_0
typedef NSInteger MTLForwardProgressUsage;
typedef NSInteger MTLTensorPlaneType;
@class MTLTensorBufferAttachments;
@interface MTLComputePipelineDescriptor (AndroiSDK26)
@property (nonatomic) MTLForwardProgressUsage forwardProgressUsage;
@end
@interface MTLTextureViewDescriptor (AndroiSDK26)
@property (nonatomic) float minLOD;
@end
#endif
#endif
